mod channels;
pub mod expand;
pub mod facets;
mod gather;
mod prf;
pub mod render;
mod scoring;
pub mod temporal;

#[cfg(test)]
mod tests;

use std::collections::HashSet;

use crate::core::domain::{now_iso8601, CandidateKind, RecallQuery, RecallResult};
use crate::core::error::Result;
use crate::http::embedder::Embedder;
use crate::store::MemoryStore;

use channels::{compute_dense_channel, compute_lexical_channel, compute_simple_channel};
use gather::is_first_person_user_query;
use prf::is_recommendation_query;
use scoring::{
    apply_temporal_boost, hydrate_candidates, load_recent_turns, score_active_candidates,
    score_contested_items, select_and_pack_candidates,
};

pub use expand::{
    content_tokens, document_token_set, expand_query_terms, idf_weighted_coverage,
    proper_noun_tokens, token_coverage_score,
};
pub use facets::extract_query_facets;
pub use render::{render_context_blocks, render_standing_rules_markdown};
pub use temporal::{parse_temporal_intent, temporal_alignment_score, TemporalIntent};

pub struct HybridRetriever<'a> {
    pub(super) store: &'a MemoryStore,
    pub(super) embedder: &'a dyn Embedder,
    pub(super) enable_facets: bool,
}

impl<'a> HybridRetriever<'a> {
    pub fn new(store: &'a MemoryStore, embedder: &'a dyn Embedder) -> Self {
        Self {
            store,
            embedder,
            enable_facets: true,
        }
    }

    pub fn with_facets(mut self, enabled: bool) -> Self {
        self.enable_facets = enabled;
        self
    }

    pub fn recall(&self, query: &RecallQuery) -> Result<RecallResult> {
        let effective_scopes = query.effective_scopes();
        let mut standing_rules = self
            .store
            .list_active_standing_rules_multi(&effective_scopes, 40)?;
        if let Some(ref author) = query.author_filter {
            standing_rules.retain(|rule| rule.author_id == *author);
        }
        let candidate_pool = (query.limit.max(4) * 6).max(60);
        let prefer_user_chunks = is_first_person_user_query(&query.text);

        let gathered =
            self.gather_signals(query, &effective_scopes, candidate_pool, prefer_user_chunks)?;

        let dense_channel = compute_dense_channel(&gathered.signals);
        let lex_channel = compute_lexical_channel(&gathered.signals);
        let entity_channel = compute_simple_channel(&gathered.signals, |s| s.entity);

        let already_injected = match query.conversation_id {
            Some(ref cid) => self.store.get_injected_ids(cid)?,
            None => HashSet::new(),
        };

        let mut hydrated =
            hydrate_candidates(self.store, query, &gathered.signals, &already_injected)?;

        let fallback_now;
        let temporal_ref = match query.reference_time.as_deref().or(query.as_of.as_deref()) {
            Some(ts) => Some(ts),
            None => {
                fallback_now = now_iso8601();
                Some(fallback_now.as_str())
            }
        };
        let temporal_intent = parse_temporal_intent(&query.text, temporal_ref);

        score_active_candidates(
            &query.text,
            gathered.has_dense,
            &gathered.signals,
            &dense_channel,
            &lex_channel,
            &entity_channel,
            &mut hydrated.active,
        );

        apply_temporal_boost(&temporal_intent, temporal_ref, &mut hydrated.active);

        if !is_recommendation_query(&query.text) {
            if let (Some(qvec), Some(index)) =
                (gathered.query_vector.as_ref(), gathered.vec_index.as_ref())
            {
                if gathered.has_dense && hydrated.active.len() >= 3 {
                    let (prf_channel, cluster_channel) = self.compute_prf_and_cluster_channels(
                        qvec,
                        index,
                        candidate_pool,
                        prefer_user_chunks,
                        &hydrated.active,
                        &dense_channel,
                        &gathered.signals,
                    )?;
                    for loaded in &mut hydrated.active {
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

        score_contested_items(
            gathered.has_dense,
            &dense_channel,
            &lex_channel,
            &entity_channel,
            &mut hydrated.contested,
        );

        let packed = select_and_pack_candidates(
            query,
            hydrated.active,
            hydrated.contested,
            &hydrated.superseded_source_events,
        );

        let recent_turns =
            load_recent_turns(self.store, query, &packed.raw_evidence, &already_injected)?;

        Ok(RecallResult {
            standing_rules,
            raw_evidence: packed.raw_evidence,
            distilled_notes: packed.distilled_notes,
            contested_items: packed.contested_items,
            recent_turns,
            new_injected_ids: packed.new_injected_ids,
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
}
