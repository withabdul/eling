use std::collections::HashSet;

use crate::core::domain::{CandidateKind, MemoryEvent, RecallQuery, ScoredCandidate};
use crate::core::error::Result;
use crate::core::similarity::{jaccard_similarity, meaningful_tokens};
use crate::store::MemoryStore;

use super::hydrate::LoadedCandidate;

const READ_NEAR_DUPLICATE_THRESHOLD: f64 = 0.72;

pub(in crate::retrieval) struct PackedCandidates {
    pub(in crate::retrieval) raw_evidence: Vec<ScoredCandidate>,
    pub(in crate::retrieval) distilled_notes: Vec<ScoredCandidate>,
    pub(in crate::retrieval) contested_items: Vec<ScoredCandidate>,
    pub(in crate::retrieval) new_injected_ids: Vec<String>,
}

pub(in crate::retrieval) fn select_and_pack_candidates(
    query: &RecallQuery,
    mut loaded_active: Vec<LoadedCandidate>,
    mut contested_items: Vec<ScoredCandidate>,
    superseded_source_events: &HashSet<String>,
) -> PackedCandidates {
    let active_has_superseding = loaded_active
        .iter()
        .any(|c| c.candidate.supersedes_id.is_some());

    loaded_active.sort_by(|a, b| b.candidate.score.total_cmp(&a.candidate.score));
    contested_items.sort_by(|a, b| b.score.total_cmp(&a.score));

    let mut seen_normalized: HashSet<String> = HashSet::new();
    let mut selected_tokens: Vec<(Option<String>, HashSet<String>)> = Vec::new();
    let mut curated_selected: Vec<ScoredCandidate> = Vec::new();
    let mut raw_selected = 0usize;

    for loaded in loaded_active {
        let cand = loaded.candidate;
        if active_has_superseding
            && cand.kind == CandidateKind::RawEvent
            && superseded_source_events.contains(&cand.id)
        {
            continue;
        }
        if cand.kind == CandidateKind::RawEvent && raw_selected >= query.raw_slot_limit {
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
        if cand.kind == CandidateKind::RawEvent {
            raw_selected += 1;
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
        match cand.kind {
            CandidateKind::RawEvent => raw_evidence.push(cand),
            CandidateKind::CuratedItem => distilled_notes.push(cand),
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

    PackedCandidates {
        raw_evidence,
        distilled_notes,
        contested_items,
        new_injected_ids,
    }
}

pub(in crate::retrieval) fn load_recent_turns(
    store: &MemoryStore,
    query: &RecallQuery,
    raw_evidence: &[ScoredCandidate],
    already_injected: &HashSet<String>,
) -> Result<Vec<MemoryEvent>> {
    if query.recent_turns_limit == 0 {
        return Ok(Vec::new());
    }
    let included_raw_ids: HashSet<&str> = raw_evidence.iter().map(|c| c.id.as_str()).collect();
    let effective_scopes = query.effective_scopes();
    let turns = store
        .recent_events_multi(
            &effective_scopes,
            query.author_filter.as_deref(),
            query.recent_turns_limit + 4,
        )?
        .into_iter()
        .filter(|evt| {
            !included_raw_ids.contains(evt.id.as_str())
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
        .collect();
    Ok(turns)
}

fn normalize_dedupe_key(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
