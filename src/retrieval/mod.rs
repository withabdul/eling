pub mod expand;
pub mod facets;
pub mod render;
pub mod temporal;

use std::collections::{HashMap, HashSet};

use crate::core::domain::{
    normalize_vector, now_iso8601, CandidateKind, ItemStatus, MemoryItem, RecallQuery,
    RecallResult, ScoredCandidate,
};
use crate::core::error::Result;
use crate::core::similarity::{jaccard_similarity, meaningful_tokens};
use crate::http::embedder::Embedder;
use crate::store::{MemoryStore, ScopedVectorIndex};

pub use expand::{
    content_tokens, document_token_set, expand_query_terms, idf_weighted_coverage,
    proper_noun_tokens, token_coverage_score,
};
pub use facets::extract_query_facets;
pub use render::{render_context_blocks, render_standing_rules_markdown};
pub use temporal::{parse_temporal_intent, temporal_alignment_score, TemporalIntent};

const RANK_K: f64 = 20.0;
const READ_NEAR_DUPLICATE_THRESHOLD: f64 = 0.72;
const MAX_CLUSTER_EXPANSION_VECTORS: usize = 25_000;

type ScoreMap = HashMap<(String, CandidateKind), f64>;

#[derive(Debug, Default, Clone)]
struct CandidateSignals {
    dense_doc: f64,
    dense_chunk_max: f64,
    dense_chunk_top2: f64,
    fts_doc: f64,
    fts_chunk_max: f64,
    fts_chunk_top2: f64,
    fts_phrase: f64,
    sqe: f64,
    literal: f64,
    entity: f64,
    best_facet: f64,
    facet_hits: usize,
}

struct LoadedCandidate {
    key: (String, CandidateKind),
    session_id: Option<String>,
    candidate: ScoredCandidate,
}

pub struct HybridRetriever<'a> {
    store: &'a MemoryStore,
    embedder: &'a dyn Embedder,
}

impl<'a> HybridRetriever<'a> {
    pub fn new(store: &'a MemoryStore, embedder: &'a dyn Embedder) -> Self {
        Self { store, embedder }
    }

    pub fn recall(&self, query: &RecallQuery) -> Result<RecallResult> {
        let standing_rules = self
            .store
            .list_active_standing_rules(&query.scope_uri, 40)?;
        let candidate_pool = (query.limit.max(4) * 6).max(60);
        let prefer_user_chunks = is_first_person_user_query(&query.text);

        let fts_doc_hits = self
            .store
            .search_fts(&query.text, &query.scope_uri, candidate_pool)?;
        let fts_chunk_hits = self.store.search_fts_chunks(
            &query.text,
            &query.scope_uri,
            candidate_pool,
            prefer_user_chunks,
        )?;
        let fts_phrase_hits =
            self.store
                .search_fts_phrases(&query.text, &query.scope_uri, candidate_pool)?;

        let query_vector = self.embedder.embed_query(&query.text)?;
        let (vec_index, vec_doc_hits, vec_chunk_hits) = match query_vector {
            Some(ref qvec) => {
                let index = self
                    .store
                    .load_scoped_vectors(&query.scope_uri, qvec.len())?;
                let docs = index.search_docs(qvec, candidate_pool);
                let chunks = index.search_chunks(qvec, candidate_pool, prefer_user_chunks);
                (Some(index), docs, chunks)
            }
            None => (None, Vec::new(), Vec::new()),
        };

        let entity_hits =
            self.store
                .search_by_entities(&query.text, &query.scope_uri, candidate_pool)?;

        let mut signals: HashMap<(String, CandidateKind), CandidateSignals> = HashMap::new();

        for (id, kind, score) in &fts_doc_hits {
            signals.entry((id.clone(), *kind)).or_default().fts_doc = *score;
        }
        for (id, kind, max_s, top2_s) in &fts_chunk_hits {
            let entry = signals.entry((id.clone(), *kind)).or_default();
            entry.fts_chunk_max = *max_s;
            entry.fts_chunk_top2 = *top2_s;
        }
        for (id, kind, score) in &fts_phrase_hits {
            signals.entry((id.clone(), *kind)).or_default().fts_phrase = *score;
        }
        for (id, kind, score) in &vec_doc_hits {
            signals.entry((id.clone(), *kind)).or_default().dense_doc = *score;
        }
        for (id, kind, max_s, top2_s) in &vec_chunk_hits {
            let entry = signals.entry((id.clone(), *kind)).or_default();
            entry.dense_chunk_max = *max_s;
            entry.dense_chunk_top2 = *top2_s;
        }
        for (id, kind, score) in &entity_hits {
            signals.entry((id.clone(), *kind)).or_default().entity = *score;
        }

        let has_dense = !vec_doc_hits.is_empty() || !vec_chunk_hits.is_empty();
        let lexical_sparse = (fts_doc_hits.is_empty() && fts_chunk_hits.is_empty())
            || (!has_dense && fts_doc_hits.len() < 3 && fts_chunk_hits.len() < 3);

        if lexical_sparse {
            if let Some(expanded) = expand_query_terms(&query.text) {
                for (id, kind, score) in
                    self.store
                        .search_fts(&expanded, &query.scope_uri, candidate_pool)?
                {
                    let entry = signals.entry((id, kind)).or_default();
                    if score > entry.sqe {
                        entry.sqe = score;
                    }
                }
                for (id, kind, max_s, _) in self.store.search_fts_chunks(
                    &expanded,
                    &query.scope_uri,
                    candidate_pool,
                    prefer_user_chunks,
                )? {
                    let entry = signals.entry((id, kind)).or_default();
                    if max_s > entry.sqe {
                        entry.sqe = max_s;
                    }
                }
            }
        }

        if fts_doc_hits.is_empty() && fts_chunk_hits.is_empty() && query.text.trim().len() >= 3 {
            let literal_hits = self.store.grep_literal(
                &query.text,
                &query.scope_uri,
                false,
                query.limit.max(4),
            )?;
            for (rank, evt) in literal_hits.iter().enumerate() {
                signals
                    .entry((evt.id.clone(), CandidateKind::RawEvent))
                    .or_default()
                    .literal = rank_decay(rank);
            }
        }

        let facets = extract_query_facets(&query.text);
        if !facets.is_empty() {
            let facet_vec_index = vec_index.as_ref().filter(|_| has_dense);
            self.accumulate_facet_signals(
                &facets,
                &query.scope_uri,
                candidate_pool,
                facet_vec_index,
                prefer_user_chunks,
                &mut signals,
            )?;
        }

        let dense_channel = compute_dense_channel(&signals);
        let lex_channel = compute_lexical_channel(&signals);
        let entity_channel = compute_simple_channel(&signals, |s| s.entity);

        let already_injected = match query.conversation_id {
            Some(ref cid) => self.store.get_injected_ids(cid)?,
            None => HashSet::new(),
        };

        let mut loaded_active: Vec<LoadedCandidate> = Vec::new();
        let mut contested_items: Vec<ScoredCandidate> = Vec::new();
        let mut superseded_source_events: HashSet<String> = HashSet::new();

        for key in signals.keys() {
            let (ref id, kind) = *key;
            if already_injected.contains(id) {
                continue;
            }
            match kind {
                CandidateKind::CuratedItem => {
                    let Some(item) = self.store.get_item(id)? else {
                        continue;
                    };
                    if !item.source_event_ids.is_empty()
                        && item
                            .source_event_ids
                            .iter()
                            .all(|src| already_injected.contains(src))
                    {
                        continue;
                    }
                    if !is_item_visible(&item, query.as_of.as_deref()) {
                        if item.status == ItemStatus::Superseded {
                            for src in item.source_event_ids {
                                superseded_source_events.insert(src);
                            }
                        }
                        continue;
                    }
                    let candidate = ScoredCandidate {
                        id: item.id,
                        kind: CandidateKind::CuratedItem,
                        item_type: Some(item.item_type),
                        status: Some(item.status),
                        author_id: None,
                        content: item.content,
                        occurred_at: item.valid_from,
                        score: 0.0,
                        verification_status: item.verification_status,
                        source_event_ids: item.source_event_ids,
                        supersedes_id: item.supersedes_id,
                    };
                    if item.status == ItemStatus::Contested {
                        if query.include_contested {
                            contested_items.push(candidate);
                        }
                    } else {
                        loaded_active.push(LoadedCandidate {
                            key: key.clone(),
                            session_id: None,
                            candidate,
                        });
                    }
                }
                CandidateKind::RawEvent => {
                    let Some(evt) = self.store.get_event(id)? else {
                        continue;
                    };
                    if let Some(ref as_of) = query.as_of {
                        if evt.occurred_at.as_str() > as_of.as_str() {
                            continue;
                        }
                    }
                    let session_id = Some(evt.session_id);
                    let candidate = ScoredCandidate {
                        id: evt.id,
                        kind: CandidateKind::RawEvent,
                        item_type: None,
                        status: None,
                        author_id: Some(evt.author_id),
                        content: evt.content_raw,
                        occurred_at: evt.occurred_at,
                        score: 0.0,
                        verification_status: evt.verification_status,
                        source_event_ids: Vec::new(),
                        supersedes_id: None,
                    };
                    loaded_active.push(LoadedCandidate {
                        key: key.clone(),
                        session_id,
                        candidate,
                    });
                }
            }
        }

        let q_tokens = content_tokens(&query.text);
        let proper_nouns = proper_noun_tokens(&query.text);
        let doc_token_sets: Vec<HashSet<String>> = loaded_active
            .iter()
            .map(|c| document_token_set(&c.candidate.content))
            .collect();
        let idf_map = compute_pool_idf(&q_tokens, &doc_token_sets);

        let query_lower = query.text.trim().to_lowercase();
        let fallback_now;
        let temporal_ref = match query.reference_time.as_deref().or(query.as_of.as_deref()) {
            Some(ts) => Some(ts),
            None => {
                fallback_now = now_iso8601();
                Some(fallback_now.as_str())
            }
        };
        let temporal_intent = parse_temporal_intent(&query.text, temporal_ref);

        for (loaded, doc_tokens) in loaded_active.iter_mut().zip(doc_token_sets.iter()) {
            let sig = signals.get(&loaded.key).cloned().unwrap_or_default();
            let d_ch = dense_channel.get(&loaded.key).copied().unwrap_or(0.0);
            let l_ch = lex_channel.get(&loaded.key).copied().unwrap_or(0.0);
            let e_ch = entity_channel.get(&loaded.key).copied().unwrap_or(0.0);
            let idf_cov = idf_weighted_coverage(&q_tokens, doc_tokens, &idf_map, &proper_nouns);

            let mut score = if has_dense {
                0.64 * d_ch + 0.20 * l_ch + 0.08 * idf_cov + 0.08 * (d_ch * l_ch).sqrt()
            } else {
                0.72 * l_ch + 0.28 * idf_cov
            };

            if sig.best_facet > 0.0 {
                let facet_blended = 0.42 * score + 0.58 * sig.best_facet;
                score = score.max(facet_blended);
                if sig.facet_hits >= 2 {
                    score += 0.04;
                }
            }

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

        let max_pre_temporal = loaded_active
            .iter()
            .map(|c| c.candidate.score)
            .fold(0.0_f64, f64::max);

        if temporal_intent.has_signal() && max_pre_temporal > 0.0 {
            let (temp_weight, rel_exp) = if temporal_intent.has_range_filter() {
                (0.14, 1.3)
            } else if temporal_intent.has_explicit_window() {
                (0.08, 2.3)
            } else {
                (0.04, 2.4)
            };
            for loaded in &mut loaded_active {
                let rel_gate = (loaded.candidate.score / max_pre_temporal)
                    .clamp(0.0, 1.0)
                    .powf(rel_exp);
                let t_score = temporal_alignment_score(
                    &temporal_intent,
                    &loaded.candidate.occurred_at,
                    temporal_ref,
                    &loaded.candidate.content,
                );
                loaded.candidate.score += temp_weight * rel_gate * t_score;
            }
        }

        let is_recommendation = is_recommendation_query(&query.text);
        if !is_recommendation {
            if let (Some(qvec), Some(index)) = (query_vector.as_ref(), vec_index.as_ref()) {
                if has_dense && loaded_active.len() >= 3 {
                    let (prf_channel, cluster_channel) = self.compute_prf_and_cluster_channels(
                        qvec,
                        index,
                        candidate_pool,
                        prefer_user_chunks,
                        &loaded_active,
                        &dense_channel,
                        &signals,
                    )?;
                    for loaded in &mut loaded_active {
                        let prf_s = prf_channel.get(&loaded.key).copied().unwrap_or(0.0);
                        if prf_s > 0.0 {
                            loaded.candidate.score += 0.08 * prf_s;
                        }
                        let cluster_s = cluster_channel.get(&loaded.key).copied().unwrap_or(0.0);
                        if cluster_s > 0.0 {
                            let d_ch = dense_channel.get(&loaded.key).copied().unwrap_or(0.0);
                            let l_ch = lex_channel.get(&loaded.key).copied().unwrap_or(0.0);
                            if d_ch >= 0.22 || l_ch >= 0.18 || cluster_s >= 0.44 {
                                loaded.candidate.score += 0.25 * cluster_s;
                            }
                        }
                    }
                }
            }
        }

        for cand in &mut contested_items {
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

        let active_has_superseding = loaded_active
            .iter()
            .any(|c| c.candidate.supersedes_id.is_some());

        loaded_active.sort_by(|a, b| b.candidate.score.total_cmp(&a.candidate.score));
        contested_items.sort_by(|a, b| b.score.total_cmp(&a.score));

        let mut seen_normalized: HashSet<String> = HashSet::new();
        let mut selected_tokens: Vec<(Option<String>, HashSet<String>)> = Vec::new();
        let mut curated_selected: Vec<ScoredCandidate> = Vec::new();
        for loaded in loaded_active {
            let cand = loaded.candidate;
            if active_has_superseding
                && cand.kind == CandidateKind::RawEvent
                && superseded_source_events.contains(&cand.id)
            {
                continue;
            }
            let norm = normalize_dedupe_key(&cand.content);
            if !seen_normalized.insert(norm) {
                continue;
            }
            let tokens = meaningful_tokens(&cand.content);
            if tokens.len() >= 3 {
                let duplicate = selected_tokens.iter().any(|(prev_sid, prev_tokens)| {
                    let distinct_sessions = loaded.session_id.is_some()
                        && prev_sid.is_some()
                        && loaded.session_id != *prev_sid;
                    let similar =
                        jaccard_similarity(&tokens, prev_tokens) >= READ_NEAR_DUPLICATE_THRESHOLD;
                    !distinct_sessions && similar
                });
                if duplicate {
                    continue;
                }
            }
            selected_tokens.push((loaded.session_id, tokens));
            curated_selected.push(cand);
            if curated_selected.len() >= query.limit {
                break;
            }
        }

        let mut raw_evidence: Vec<ScoredCandidate> = Vec::new();
        let mut distilled_notes: Vec<ScoredCandidate> = Vec::new();

        for cand in curated_selected {
            if cand.kind == CandidateKind::RawEvent && raw_evidence.len() < query.raw_slot_limit {
                raw_evidence.push(cand);
            } else {
                distilled_notes.push(cand);
            }
        }

        raw_evidence.sort_by(|a, b| a.occurred_at.cmp(&b.occurred_at));
        distilled_notes.sort_by(|a, b| a.occurred_at.cmp(&b.occurred_at));
        contested_items.sort_by(|a, b| a.occurred_at.cmp(&b.occurred_at));

        let mut new_injected_ids = Vec::new();
        for c in &raw_evidence {
            new_injected_ids.push(c.id.clone());
        }
        for c in &distilled_notes {
            new_injected_ids.push(c.id.clone());
        }
        for c in &contested_items {
            new_injected_ids.push(c.id.clone());
        }

        let included_raw_ids: HashSet<String> = raw_evidence.iter().map(|c| c.id.clone()).collect();
        let recent_turns = if query.recent_turns_limit > 0 {
            self.store
                .recent_events(&query.scope_uri, query.recent_turns_limit + 4)?
                .into_iter()
                .filter(|evt| {
                    !included_raw_ids.contains(&evt.id)
                        && !already_injected.contains(&evt.id)
                        && query
                            .as_of
                            .as_deref()
                            .is_none_or(|ts| evt.occurred_at.as_str() <= ts)
                })
                .rev()
                .take(query.recent_turns_limit)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect()
        } else {
            Vec::new()
        };

        Ok(RecallResult {
            standing_rules,
            raw_evidence,
            distilled_notes,
            contested_items,
            recent_turns,
            new_injected_ids,
        })
    }

    pub fn recall_and_record_delta(&self, query: &RecallQuery) -> Result<RecallResult> {
        let result = self.recall(query)?;
        if let Some(ref cid) = query.conversation_id {
            self.store
                .record_injected_ids(cid, &result.new_injected_ids)?;
        }
        let touched_items: Vec<String> = result
            .distilled_notes
            .iter()
            .chain(result.contested_items.iter())
            .filter(|c| c.kind == CandidateKind::CuratedItem)
            .map(|c| c.id.clone())
            .collect();
        self.store.touch_items(&touched_items)?;
        Ok(result)
    }

    fn accumulate_facet_signals(
        &self,
        facets: &[String],
        scope_uri: &crate::core::domain::ScopeUri,
        candidate_pool: usize,
        vec_index: Option<&ScopedVectorIndex>,
        prefer_user_chunks: bool,
        signals: &mut HashMap<(String, CandidateKind), CandidateSignals>,
    ) -> Result<()> {
        let sub_limit = (candidate_pool / 2).max(20);
        for facet in facets {
            let mut sub_signals: HashMap<(String, CandidateKind), CandidateSignals> =
                HashMap::new();

            for (id, kind, score) in self.store.search_fts(facet, scope_uri, sub_limit)? {
                sub_signals.entry((id, kind)).or_default().fts_doc = score;
            }
            for (id, kind, max_s, top2_s) in
                self.store
                    .search_fts_chunks(facet, scope_uri, sub_limit, prefer_user_chunks)?
            {
                let e = sub_signals.entry((id, kind)).or_default();
                e.fts_chunk_max = max_s;
                e.fts_chunk_top2 = top2_s;
            }
            for (id, kind, score) in self.store.search_fts_phrases(facet, scope_uri, sub_limit)? {
                sub_signals.entry((id, kind)).or_default().fts_phrase = score;
            }

            let mut facet_has_dense = false;
            if let Some(index) = vec_index {
                if let Some(ref fvec) = self.embedder.embed_query(facet)? {
                    for (id, kind, score) in index.search_docs(fvec, sub_limit) {
                        sub_signals.entry((id, kind)).or_default().dense_doc = score;
                        facet_has_dense = true;
                    }
                    for (id, kind, max_s, top2_s) in
                        index.search_chunks(fvec, sub_limit, prefer_user_chunks)
                    {
                        let e = sub_signals.entry((id, kind)).or_default();
                        e.dense_chunk_max = max_s;
                        e.dense_chunk_top2 = top2_s;
                        facet_has_dense = true;
                    }
                }
            }

            let f_dense = compute_dense_channel(&sub_signals);
            let f_lex = compute_lexical_channel(&sub_signals);

            for key in sub_signals.keys() {
                let d = f_dense.get(key).copied().unwrap_or(0.0);
                let l = f_lex.get(key).copied().unwrap_or(0.0);
                let combined = if facet_has_dense {
                    0.65 * d + 0.27 * l + 0.08 * (d * l).sqrt()
                } else {
                    l
                };
                if combined <= 0.0 {
                    continue;
                }
                let entry = signals.entry(key.clone()).or_default();
                if combined > entry.best_facet {
                    entry.best_facet = combined;
                }
                if combined >= 0.50 {
                    entry.facet_hits += 1;
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn compute_prf_and_cluster_channels(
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

fn is_recommendation_query(query: &str) -> bool {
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

fn is_first_person_user_query(query: &str) -> bool {
    let lower = query.to_lowercase();
    for assistant_cue in [
        "you recommended",
        "you suggested",
        "you gave",
        "you told",
        "you listed",
        "you mentioned",
        "your recommendation",
        "your suggestion",
        "assistant",
        "kamu rekomendasikan",
        "kamu sarankan",
        "yang kamu sebut",
    ] {
        if lower.contains(assistant_cue) {
            return false;
        }
    }
    for word in lower.split(|c: char| !c.is_alphanumeric()) {
        if matches!(
            word,
            "i" | "my" | "me" | "mine" | "myself" | "saya" | "aku" | "gw" | "gue" | "gua"
        ) {
            return true;
        }
    }
    false
}

fn rank_decay(rank: usize) -> f64 {
    (RANK_K + 1.0) / (RANK_K + (rank as f64) + 1.0)
}

fn compute_dense_channel(
    signals: &HashMap<(String, CandidateKind), CandidateSignals>,
) -> HashMap<(String, CandidateKind), f64> {
    let mut raw: Vec<((String, CandidateKind), f64)> = Vec::new();
    for (key, s) in signals {
        let has_chunk = s.dense_chunk_max > 0.0;
        let has_doc = s.dense_doc > 0.0;
        let val = match (has_chunk, has_doc) {
            (true, true) => {
                0.72 * s.dense_chunk_max + 0.18 * s.dense_chunk_top2 + 0.10 * s.dense_doc
            }
            (true, false) => 0.80 * s.dense_chunk_max + 0.20 * s.dense_chunk_top2,
            (false, true) => s.dense_doc,
            (false, false) => 0.0,
        };
        if val > 0.0 {
            raw.push((key.clone(), val));
        }
    }
    if raw.is_empty() {
        return HashMap::new();
    }
    raw.sort_by(|a, b| b.1.total_cmp(&a.1));
    let max_val = raw[0].1;
    let floor = (max_val - 0.30).max(0.0);
    let span = (max_val - floor).max(1e-6);

    let mut out = HashMap::with_capacity(raw.len());
    for (rank, (key, val)) in raw.into_iter().enumerate() {
        let mag = ((val - floor) / span).clamp(0.0, 1.0);
        let rrf = rank_decay(rank);
        out.insert(key, 0.72 * mag + 0.28 * rrf);
    }
    out
}

fn compute_lexical_channel(
    signals: &HashMap<(String, CandidateKind), CandidateSignals>,
) -> HashMap<(String, CandidateKind), f64> {
    let doc_norm = normalize_scored_channel(signals, |s| s.fts_doc);
    let chunk_norm = normalize_scored_channel(signals, |s| {
        if s.fts_chunk_max > 0.0 {
            0.78 * s.fts_chunk_max + 0.22 * s.fts_chunk_top2
        } else {
            0.0
        }
    });
    let phrase_norm = normalize_scored_channel(signals, |s| s.fts_phrase);
    let sqe_norm = normalize_scored_channel(signals, |s| s.sqe);

    let mut out = HashMap::new();
    for (key, s) in signals {
        let d = doc_norm.get(key).copied().unwrap_or(0.0);
        let c = chunk_norm.get(key).copied().unwrap_or(0.0);
        let p = phrase_norm.get(key).copied().unwrap_or(0.0);
        let q = sqe_norm.get(key).copied().unwrap_or(0.0);

        let primary = if key.1 == CandidateKind::RawEvent && !chunk_norm.is_empty() {
            if !phrase_norm.is_empty() {
                0.55 * c + 0.33 * d + 0.12 * p
            } else {
                0.62 * c + 0.38 * d
            }
        } else if !phrase_norm.is_empty() {
            0.85 * d + 0.15 * p
        } else {
            d
        };

        let mut combined = primary;
        if q > 0.0 {
            combined = combined.max(0.65 * q);
        }
        if s.literal > 0.0 {
            combined = combined.max(0.75 * s.literal);
        }
        if combined > 0.0 {
            out.insert(key.clone(), combined.clamp(0.0, 1.0));
        }
    }
    out
}

fn normalize_scored_channel<F>(
    signals: &HashMap<(String, CandidateKind), CandidateSignals>,
    extractor: F,
) -> HashMap<(String, CandidateKind), f64>
where
    F: Fn(&CandidateSignals) -> f64,
{
    let mut items: Vec<((String, CandidateKind), f64)> = signals
        .iter()
        .filter_map(|(k, s)| {
            let v = extractor(s);
            if v > 0.0 {
                Some((k.clone(), v))
            } else {
                None
            }
        })
        .collect();
    if items.is_empty() {
        return HashMap::new();
    }
    items.sort_by(|a, b| b.1.total_cmp(&a.1));
    let max_val = items[0].1.max(1e-6);

    let mut out = HashMap::with_capacity(items.len());
    for (rank, (key, val)) in items.into_iter().enumerate() {
        let mag = (val / max_val).clamp(0.0, 1.0);
        let rrf = rank_decay(rank);
        out.insert(key, 0.75 * mag + 0.25 * rrf);
    }
    out
}

fn compute_simple_channel<F>(
    signals: &HashMap<(String, CandidateKind), CandidateSignals>,
    extractor: F,
) -> HashMap<(String, CandidateKind), f64>
where
    F: Fn(&CandidateSignals) -> f64,
{
    let mut max_val = 0.0_f64;
    for s in signals.values() {
        let v = extractor(s);
        if v > max_val {
            max_val = v;
        }
    }
    if max_val <= 0.0 {
        return HashMap::new();
    }
    let mut out = HashMap::new();
    for (k, s) in signals {
        let v = extractor(s);
        if v > 0.0 {
            out.insert(k.clone(), (v / max_val).clamp(0.0, 1.0));
        }
    }
    out
}

fn compute_pool_idf(
    query_tokens: &[String],
    doc_token_sets: &[HashSet<String>],
) -> HashMap<String, f64> {
    let mut idf = HashMap::new();
    if query_tokens.is_empty() || doc_token_sets.is_empty() {
        return idf;
    }
    let n = doc_token_sets.len() as f64;
    for tok in query_tokens {
        let df = doc_token_sets
            .iter()
            .filter(|set| set.contains(tok))
            .count() as f64;
        let weight = ((n + 1.0) / (df + 1.0)).ln() + 1.0;
        idf.insert(tok.clone(), weight);
    }
    idf
}

fn is_item_visible(item: &MemoryItem, as_of: Option<&str>) -> bool {
    if item.status == ItemStatus::Deleted {
        return false;
    }
    match as_of {
        Some(ts) => {
            if item.valid_from.as_str() > ts {
                return false;
            }
            match item.valid_to {
                Some(ref end) => end.as_str() > ts,
                None => true,
            }
        }
        None => matches!(item.status, ItemStatus::Active | ItemStatus::Contested),
    }
}

fn normalize_dedupe_key(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
