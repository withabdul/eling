pub mod expand;
pub mod render;

use std::collections::{HashMap, HashSet};

use crate::core::domain::{
    CandidateKind, ItemStatus, MemoryItem, RecallQuery, RecallResult, ScoredCandidate,
};
use crate::core::error::Result;
use crate::core::similarity::{jaccard_similarity, meaningful_tokens};
use crate::http::embedder::Embedder;
use crate::store::MemoryStore;

pub use expand::{expand_query_terms, token_coverage_score};
pub use render::{render_context_blocks, render_standing_rules_markdown};

const RRF_K: f64 = 60.0;
const ENTITY_RRF_WEIGHT: f64 = 0.85;
const SQE_TOP_SCORE_THRESHOLD: f64 = 0.0175;
const SQE_RRF_WEIGHT: f64 = 0.5;
const READ_NEAR_DUPLICATE_THRESHOLD: f64 = 0.72;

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
        let candidate_pool = (query.limit.max(4)) * 4;

        let fts_hits = self
            .store
            .search_fts(&query.text, &query.scope_uri, candidate_pool)?;
        let vec_hits = match self.embedder.embed_query(&query.text)? {
            Some(ref qvec) => self
                .store
                .search_vectors(qvec, &query.scope_uri, candidate_pool)?,
            None => Vec::new(),
        };
        let entity_hits =
            self.store
                .search_by_entities(&query.text, &query.scope_uri, candidate_pool)?;

        let mut fused: HashMap<(String, CandidateKind), f64> = HashMap::new();
        for (rank, (id, kind, _)) in fts_hits.iter().enumerate() {
            let entry = fused.entry((id.clone(), *kind)).or_insert(0.0);
            *entry += 1.0 / (RRF_K + (rank as f64) + 1.0);
        }
        for (rank, (id, kind, _)) in vec_hits.iter().enumerate() {
            let entry = fused.entry((id.clone(), *kind)).or_insert(0.0);
            *entry += 1.0 / (RRF_K + (rank as f64) + 1.0);
        }
        for (rank, (id, kind, _)) in entity_hits.iter().enumerate() {
            let entry = fused.entry((id.clone(), *kind)).or_insert(0.0);
            *entry += ENTITY_RRF_WEIGHT / (RRF_K + (rank as f64) + 1.0);
        }

        let top_score = fused.values().copied().fold(0.0_f64, f64::max);
        if fts_hits.is_empty() || top_score < SQE_TOP_SCORE_THRESHOLD {
            if let Some(expanded) = expand_query_terms(&query.text) {
                let sqe_hits =
                    self.store
                        .search_fts(&expanded, &query.scope_uri, candidate_pool)?;
                for (rank, (id, kind, _)) in sqe_hits.iter().enumerate() {
                    let entry = fused.entry((id.clone(), *kind)).or_insert(0.0);
                    *entry += SQE_RRF_WEIGHT / (RRF_K + (rank as f64) + 1.0);
                }
            }
        }

        if fts_hits.is_empty() && query.text.trim().len() >= 3 {
            let literal_hits = self.store.grep_literal(
                &query.text,
                &query.scope_uri,
                false,
                query.limit.max(4),
            )?;
            for (rank, evt) in literal_hits.iter().enumerate() {
                let entry = fused
                    .entry((evt.id.clone(), CandidateKind::RawEvent))
                    .or_insert(0.0);
                *entry += 1.0 / (RRF_K + (rank as f64) + 1.0);
            }
        }

        let already_injected = match query.conversation_id {
            Some(ref cid) => self.store.get_injected_ids(cid)?,
            None => HashSet::new(),
        };

        let query_lower = query.text.trim().to_lowercase();
        let mut active_candidates: Vec<ScoredCandidate> = Vec::new();
        let mut contested_items: Vec<ScoredCandidate> = Vec::new();
        let mut superseded_source_events: HashSet<String> = HashSet::new();

        for ((id, kind), base_score) in fused {
            if already_injected.contains(&id) {
                continue;
            }
            match kind {
                CandidateKind::CuratedItem => {
                    let Some(item) = self.store.get_item(&id)? else {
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
                    let mut score = base_score;
                    if item.verification_status.is_verified() {
                        score += 0.002;
                    }
                    score += token_coverage_score(&query.text, &item.content) * 0.004;
                    if !query_lower.is_empty() && item.content.to_lowercase().contains(&query_lower)
                    {
                        score += 0.003;
                    }
                    let candidate = ScoredCandidate {
                        id: item.id,
                        kind: CandidateKind::CuratedItem,
                        item_type: Some(item.item_type),
                        status: Some(item.status),
                        author_id: None,
                        content: item.content,
                        occurred_at: item.valid_from,
                        score,
                        verification_status: item.verification_status,
                        source_event_ids: item.source_event_ids,
                        supersedes_id: item.supersedes_id,
                    };
                    if item.status == ItemStatus::Contested {
                        if query.include_contested {
                            contested_items.push(candidate);
                        }
                    } else {
                        active_candidates.push(candidate);
                    }
                }
                CandidateKind::RawEvent => {
                    let Some(evt) = self.store.get_event(&id)? else {
                        continue;
                    };
                    if let Some(ref as_of) = query.as_of {
                        if evt.occurred_at.as_str() > as_of.as_str() {
                            continue;
                        }
                    }
                    let mut score = base_score;
                    if evt.verification_status.is_verified() {
                        score += 0.001;
                    }
                    score += token_coverage_score(&query.text, &evt.content_raw) * 0.004;
                    if !query_lower.is_empty()
                        && evt.content_raw.to_lowercase().contains(&query_lower)
                    {
                        score += 0.003;
                    }
                    active_candidates.push(ScoredCandidate {
                        id: evt.id,
                        kind: CandidateKind::RawEvent,
                        item_type: None,
                        status: None,
                        author_id: Some(evt.author_id),
                        content: evt.content_raw,
                        occurred_at: evt.occurred_at,
                        score,
                        verification_status: evt.verification_status,
                        source_event_ids: Vec::new(),
                        supersedes_id: None,
                    });
                }
            }
        }

        let active_has_superseding = active_candidates.iter().any(|c| c.supersedes_id.is_some());

        active_candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
        contested_items.sort_by(|a, b| b.score.total_cmp(&a.score));

        let mut seen_normalized: HashSet<String> = HashSet::new();
        let mut selected_tokens: Vec<HashSet<String>> = Vec::new();
        let mut curated_selected: Vec<ScoredCandidate> = Vec::new();
        for cand in active_candidates {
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
            if tokens.len() >= 3
                && selected_tokens
                    .iter()
                    .any(|prev| jaccard_similarity(&tokens, prev) >= READ_NEAR_DUPLICATE_THRESHOLD)
            {
                continue;
            }
            selected_tokens.push(tokens);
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
