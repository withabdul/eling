use std::collections::HashMap;

use crate::core::domain::{CandidateKind, RecallQuery, ScopeUri};
use crate::core::error::Result;
use crate::store::ScopedVectorIndex;

use super::channels::{compute_dense_channel, compute_lexical_channel, rank_decay};
use super::expand::expand_query_terms;
use super::facets::extract_query_facets;
use super::HybridRetriever;

#[derive(Debug, Default, Clone)]
pub(super) struct CandidateSignals {
    pub(super) dense_doc: f64,
    pub(super) dense_chunk_max: f64,
    pub(super) dense_chunk_top2: f64,
    pub(super) fts_doc: f64,
    pub(super) fts_chunk_max: f64,
    pub(super) fts_chunk_top2: f64,
    pub(super) fts_phrase: f64,
    pub(super) sqe: f64,
    pub(super) literal: f64,
    pub(super) entity: f64,
    pub(super) best_facet: f64,
    pub(super) facet_hits: usize,
}

pub(super) struct GatheredSignals {
    pub(super) signals: HashMap<(String, CandidateKind), CandidateSignals>,
    pub(super) query_vector: Option<Vec<f32>>,
    pub(super) vec_index: Option<ScopedVectorIndex>,
    pub(super) has_dense: bool,
}

impl<'a> HybridRetriever<'a> {
    pub(super) fn gather_signals(
        &self,
        query: &RecallQuery,
        scopes: &[ScopeUri],
        candidate_pool: usize,
        prefer_user_chunks: bool,
    ) -> Result<GatheredSignals> {
        let fts_doc_hits = self
            .store
            .search_fts_multi(&query.text, scopes, candidate_pool)?;
        let fts_chunk_hits = self.store.search_fts_chunks_multi(
            &query.text,
            scopes,
            candidate_pool,
            prefer_user_chunks,
        )?;
        let fts_phrase_hits =
            self.store
                .search_fts_phrases_multi(&query.text, scopes, candidate_pool)?;

        let query_vector = self.embedder.embed_query(&query.text)?;
        let (vec_index, vec_doc_hits, vec_chunk_hits) = match query_vector {
            Some(ref qvec) => {
                let index = self.store.load_scoped_vectors_multi(scopes, qvec.len())?;
                let docs = index.search_docs(qvec, candidate_pool);
                let chunks = index.search_chunks(qvec, candidate_pool, prefer_user_chunks);
                (Some(index), docs, chunks)
            }
            None => (None, Vec::new(), Vec::new()),
        };

        let entity_hits =
            self.store
                .search_by_entities_multi(&query.text, scopes, candidate_pool)?;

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
                        .search_fts_multi(&expanded, scopes, candidate_pool)?
                {
                    let entry = signals.entry((id, kind)).or_default();
                    if score > entry.sqe {
                        entry.sqe = score;
                    }
                }
                for (id, kind, max_s, _) in self.store.search_fts_chunks_multi(
                    &expanded,
                    scopes,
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
            let literal_hits =
                self.store
                    .grep_literal_multi(&query.text, scopes, false, query.limit.max(4))?;
            for (rank, evt) in literal_hits.iter().enumerate() {
                signals
                    .entry((evt.id.clone(), CandidateKind::RawEvent))
                    .or_default()
                    .literal = rank_decay(rank);
            }
        }

        if self.enable_facets {
            let facets = extract_query_facets(&query.text);
            if !facets.is_empty() {
                let facet_vec_index = vec_index.as_ref().filter(|_| has_dense);
                self.accumulate_facet_signals(
                    &facets,
                    scopes,
                    candidate_pool,
                    facet_vec_index,
                    prefer_user_chunks,
                    &mut signals,
                )?;
            }
        }

        Ok(GatheredSignals {
            signals,
            query_vector,
            vec_index,
            has_dense,
        })
    }

    fn accumulate_facet_signals(
        &self,
        facets: &[String],
        scopes: &[ScopeUri],
        candidate_pool: usize,
        vec_index: Option<&ScopedVectorIndex>,
        prefer_user_chunks: bool,
        signals: &mut HashMap<(String, CandidateKind), CandidateSignals>,
    ) -> Result<()> {
        let sub_limit = (candidate_pool / 2).max(20);
        for facet in facets {
            let mut sub_signals: HashMap<(String, CandidateKind), CandidateSignals> =
                HashMap::new();

            for (id, kind, score) in self.store.search_fts_multi(facet, scopes, sub_limit)? {
                sub_signals.entry((id, kind)).or_default().fts_doc = score;
            }
            for (id, kind, max_s, top2_s) in
                self.store
                    .search_fts_chunks_multi(facet, scopes, sub_limit, prefer_user_chunks)?
            {
                let e = sub_signals.entry((id, kind)).or_default();
                e.fts_chunk_max = max_s;
                e.fts_chunk_top2 = top2_s;
            }
            for (id, kind, score) in self
                .store
                .search_fts_phrases_multi(facet, scopes, sub_limit)?
            {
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
}

pub(super) fn is_first_person_user_query(query: &str) -> bool {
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
