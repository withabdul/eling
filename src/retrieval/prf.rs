use std::collections::HashMap;

use crate::core::domain::{normalize_vector, CandidateKind};
use crate::core::error::Result;
use crate::store::ScopedVectorIndex;

use super::channels::{compute_dense_channel, ScoreMap};
use super::gather::CandidateSignals;
use super::scoring::LoadedCandidate;
use super::HybridRetriever;

const MAX_CLUSTER_EXPANSION_VECTORS: usize = 25_000;

impl<'a> HybridRetriever<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn compute_prf_and_cluster_channels(
        &self,
        qvec: &[f32],
        vec_index: &ScopedVectorIndex,
        candidate_pool: usize,
        prefer_user_chunks: bool,
        loaded_active: &[LoadedCandidate],
        dense_channel: &ScoreMap,
        signals: &HashMap<(String, CandidateKind), CandidateSignals>,
    ) -> Result<(ScoreMap, ScoreMap)> {
        let mut ranked_anchors: Vec<(&LoadedCandidate, f64, f64)> = loaded_active
            .iter()
            .filter_map(|c| {
                let d_ch = dense_channel.get(&c.key).copied().unwrap_or(0.0);
                let raw_peak = signals
                    .get(&c.key)
                    .map(|s| s.dense_chunk_max.max(s.dense_doc))
                    .unwrap_or(0.0);
                if d_ch >= 0.60 && raw_peak >= 0.54 {
                    Some((c, c.candidate.score, raw_peak))
                } else {
                    None
                }
            })
            .collect();
        if ranked_anchors.is_empty() {
            return Ok((HashMap::new(), HashMap::new()));
        }
        ranked_anchors.sort_by(|a, b| b.1.total_cmp(&a.1));
        let top_score = ranked_anchors[0].1;

        let anchor_weights = [1.0_f64, 0.82, 0.68];
        type AnchorEntry = (usize, (String, CandidateKind), Vec<f32>, f64);
        let mut anchors: Vec<AnchorEntry> = Vec::new();
        let mut extra_anchor_vecs: Vec<AnchorEntry> = Vec::new();

        for (idx, (cand, score, raw_peak)) in ranked_anchors.into_iter().take(3).enumerate() {
            if idx > 0 && score < top_score * 0.74 {
                break;
            }
            let conf = ((raw_peak - 0.50) / 0.25).clamp(0.45, 1.0);
            let eff_weight = anchor_weights[idx] * conf;
            let best_vec = self
                .store
                .best_vector_for_record(&cand.candidate.id, qvec)?;
            if let Some(vec) = best_vec {
                if vec.len() == qvec.len() {
                    let digest = self
                        .store
                        .user_digest_vector_for_record(&cand.candidate.id, qvec.len())?;
                    if let Some(dvec) = digest {
                        if dvec.len() == qvec.len() && vec_dot(&vec, &dvec) < 0.98 {
                            extra_anchor_vecs.push((
                                idx,
                                cand.key.clone(),
                                dvec,
                                eff_weight * 0.88,
                            ));
                        }
                    }
                    anchors.push((idx, cand.key.clone(), vec, eff_weight));
                }
            }
        }
        if anchors.is_empty() {
            return Ok((HashMap::new(), HashMap::new()));
        }

        let mut blended = vec![0.0_f32; qvec.len()];
        match anchors.as_slice() {
            [(_, _, v1, _)] => {
                for i in 0..qvec.len() {
                    blended[i] = 0.76 * qvec[i] + 0.24 * v1[i];
                }
            }
            [(_, _, v1, _), (_, _, v2, _), ..] => {
                for i in 0..qvec.len() {
                    blended[i] = 0.72 * qvec[i] + 0.18 * v1[i] + 0.10 * v2[i];
                }
            }
            [] => return Ok((HashMap::new(), HashMap::new())),
        }
        let q_prf = normalize_vector(&blended, None);

        let mut prf_signals: HashMap<(String, CandidateKind), CandidateSignals> = HashMap::new();
        for (id, kind, score) in vec_index.search_docs(&q_prf, candidate_pool) {
            prf_signals.entry((id, kind)).or_default().dense_doc = score;
        }
        for (id, kind, max_s, top2_s) in
            vec_index.search_chunks(&q_prf, candidate_pool, prefer_user_chunks)
        {
            let e = prf_signals.entry((id, kind)).or_default();
            e.dense_chunk_max = max_s;
            e.dense_chunk_top2 = top2_s;
        }
        let prf_channel = compute_dense_channel(&prf_signals);

        if vec_index.total_vectors() > MAX_CLUSTER_EXPANSION_VECTORS {
            return Ok((prf_channel, HashMap::new()));
        }

        let mut per_anchor_aff: HashMap<(String, CandidateKind), HashMap<usize, f64>> =
            HashMap::new();
        for (anchor_idx, anchor_key, anchor_vec, weight) in
            anchors.iter().chain(extra_anchor_vecs.iter())
        {
            for (id, kind, max_s, _) in
                vec_index.search_chunks(anchor_vec, candidate_pool, prefer_user_chunks)
            {
                let key = (id, kind);
                if key == *anchor_key || max_s < 0.60 {
                    continue;
                }
                let aff = weight * ((max_s - 0.60) / 0.30).clamp(0.0, 1.0);
                let entry = per_anchor_aff
                    .entry(key)
                    .or_default()
                    .entry(*anchor_idx)
                    .or_insert(0.0);
                if aff > *entry {
                    *entry = aff;
                }
            }
            for (id, kind, sim) in vec_index.search_docs(anchor_vec, candidate_pool) {
                let key = (id, kind);
                if key == *anchor_key || sim < 0.66 {
                    continue;
                }
                let aff = weight * ((sim - 0.66) / 0.24).clamp(0.0, 1.0);
                let entry = per_anchor_aff
                    .entry(key)
                    .or_default()
                    .entry(*anchor_idx)
                    .or_insert(0.0);
                if aff > *entry {
                    *entry = aff;
                }
            }
        }

        let mut cluster_channel: ScoreMap = HashMap::new();
        for (key, anchor_map) in per_anchor_aff {
            let mut max_aff = 0.0_f64;
            let mut sum_aff = 0.0_f64;
            for aff in anchor_map.values().copied() {
                if aff > max_aff {
                    max_aff = aff;
                }
                sum_aff += aff;
            }
            let other_sum = (sum_aff - max_aff).max(0.0);
            let consensus = (max_aff + 0.18 * other_sum).min(1.15);
            if consensus > 0.0 {
                cluster_channel.insert(key, consensus);
            }
        }

        Ok((prf_channel, cluster_channel))
    }
}

fn vec_dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

pub(super) fn is_recommendation_query(query: &str) -> bool {
    let lower = query.to_lowercase();
    for cue in [
        "can you recommend",
        "can you suggest",
        "could you recommend",
        "could you suggest",
        "any recommendations",
        "any suggestions",
        "recommend some",
        "suggest some",
        "what should i",
        "what would you recommend",
        "what would you suggest",
        "give me some tips",
        "give me some ideas",
        "rekomendasi",
        "saran untuk",
    ] {
        if lower.contains(cue) {
            return true;
        }
    }
    false
}
