use std::collections::HashSet;

use crate::core::domain::ScoredCandidate;
use crate::retrieval::channels::{compute_pool_idf, ScoreMap};
use crate::retrieval::expand::{
    content_tokens, document_token_set, idf_weighted_coverage, proper_noun_tokens,
};
use crate::retrieval::temporal::{temporal_alignment_score, TemporalIntent};

use super::hydrate::LoadedCandidate;

pub(in crate::retrieval) fn score_active_candidates(
    query_text: &str,
    has_dense: bool,
    dense_channel: &ScoreMap,
    lex_channel: &ScoreMap,
    entity_channel: &ScoreMap,
    loaded_active: &mut [LoadedCandidate],
) {
    let q_tokens = content_tokens(query_text);
    let proper_nouns = proper_noun_tokens(query_text);
    let doc_token_sets: Vec<HashSet<String>> = loaded_active
        .iter()
        .map(|c| document_token_set(&c.candidate.content))
        .collect();
    let idf_map = compute_pool_idf(&q_tokens, &doc_token_sets);
    let query_lower = query_text.trim().to_lowercase();

    for (loaded, doc_tokens) in loaded_active.iter_mut().zip(doc_token_sets.iter()) {
        let d_ch = dense_channel.get(&loaded.key).copied().unwrap_or(0.0);
        let l_ch = lex_channel.get(&loaded.key).copied().unwrap_or(0.0);
        let e_ch = entity_channel.get(&loaded.key).copied().unwrap_or(0.0);
        let idf_cov = idf_weighted_coverage(&q_tokens, doc_tokens, &idf_map, &proper_nouns);

        let mut score = if has_dense {
            0.64 * d_ch + 0.20 * l_ch + 0.08 * idf_cov + 0.08 * (d_ch * l_ch).sqrt()
        } else {
            0.72 * l_ch + 0.28 * idf_cov
        };

        if e_ch > 0.0 {
            score += 0.30 * e_ch;
        }
        if loaded.candidate.verification_status.is_verified() {
            score += 0.015;
        }
        if query_lower.len() >= 4
            && loaded
                .candidate
                .content
                .to_lowercase()
                .contains(&query_lower)
        {
            score += 0.03;
        }

        loaded.candidate.score = score;
    }
}

pub(in crate::retrieval) fn apply_temporal_boost(
    temporal_intent: &TemporalIntent,
    temporal_ref: Option<&str>,
    loaded_active: &mut [LoadedCandidate],
) {
    let max_pre_temporal = loaded_active
        .iter()
        .map(|c| c.candidate.score)
        .fold(0.0_f64, f64::max);

    if !temporal_intent.has_signal() || max_pre_temporal <= 0.0 {
        return;
    }

    let (temp_weight, rel_exp) = if temporal_intent.has_range_filter() {
        (0.14, 1.3)
    } else if temporal_intent.has_explicit_window() {
        (0.08, 2.3)
    } else {
        (0.04, 2.4)
    };
    for loaded in loaded_active {
        let rel_gate = (loaded.candidate.score / max_pre_temporal)
            .clamp(0.0, 1.0)
            .powf(rel_exp);
        let t_score = temporal_alignment_score(
            temporal_intent,
            &loaded.candidate.occurred_at,
            temporal_ref,
            &loaded.candidate.content,
        );
        loaded.candidate.score += temp_weight * rel_gate * t_score;
    }
}

pub(in crate::retrieval) fn score_contested_items(
    has_dense: bool,
    dense_channel: &ScoreMap,
    lex_channel: &ScoreMap,
    entity_channel: &ScoreMap,
    contested_items: &mut [ScoredCandidate],
) {
    for cand in contested_items {
        let key = (cand.id.clone(), cand.kind);
        let d_ch = dense_channel.get(&key).copied().unwrap_or(0.0);
        let l_ch = lex_channel.get(&key).copied().unwrap_or(0.0);
        let e_ch = entity_channel.get(&key).copied().unwrap_or(0.0);
        cand.score = if has_dense {
            0.56 * d_ch + 0.34 * l_ch + 0.10 * e_ch
        } else {
            0.80 * l_ch + 0.20 * e_ch
        };
    }
}
