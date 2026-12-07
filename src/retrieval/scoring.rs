use std::collections::{HashMap, HashSet};

use crate::core::domain::{
    CandidateKind, ItemStatus, MemoryEvent, MemoryItem, RecallQuery, ScoredCandidate,
};
use crate::core::error::Result;
use crate::core::similarity::{jaccard_similarity, meaningful_tokens};
use crate::store::MemoryStore;

use super::channels::{compute_pool_idf, ScoreMap};
use super::expand::{
    content_tokens, document_token_set, idf_weighted_coverage, proper_noun_tokens,
};
use super::gather::CandidateSignals;
use super::temporal::{temporal_alignment_score, TemporalIntent};

const READ_NEAR_DUPLICATE_THRESHOLD: f64 = 0.72;

pub(super) struct LoadedCandidate {
    pub(super) key: (String, CandidateKind),
    pub(super) session_id: Option<String>,
    pub(super) candidate: ScoredCandidate,
}

pub(super) struct HydratedCandidates {
    pub(super) active: Vec<LoadedCandidate>,
    pub(super) contested: Vec<ScoredCandidate>,
    pub(super) superseded_source_events: HashSet<String>,
}

pub(super) struct PackedCandidates {
    pub(super) raw_evidence: Vec<ScoredCandidate>,
    pub(super) distilled_notes: Vec<ScoredCandidate>,
    pub(super) contested_items: Vec<ScoredCandidate>,
    pub(super) new_injected_ids: Vec<String>,
}

pub(super) fn hydrate_candidates(
    store: &MemoryStore,
    query: &RecallQuery,
    signals: &HashMap<(String, CandidateKind), CandidateSignals>,
    already_injected: &HashSet<String>,
) -> Result<HydratedCandidates> {
    let mut active: Vec<LoadedCandidate> = Vec::new();
    let mut contested: Vec<ScoredCandidate> = Vec::new();
    let mut superseded_source_events: HashSet<String> = HashSet::new();

    for key in signals.keys() {
        let (ref id, kind) = *key;
        if already_injected.contains(id) {
            continue;
        }
        match kind {
            CandidateKind::CuratedItem => {
                let Some(item) = store.get_item(id)? else {
                    continue;
                };
                if query
                    .author_filter
                    .as_deref()
                    .is_some_and(|author| item.author_id != author)
                {
                    continue;
                }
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
                    author_id: Some(item.author_id),
                    scope_uri: Some(item.scope_uri),
                    content: item.content,
                    occurred_at: item.valid_from,
                    score: 0.0,
                    verification_status: item.verification_status,
                    source_event_ids: item.source_event_ids,
                    supersedes_id: item.supersedes_id,
                };
                if item.status == ItemStatus::Contested {
                    if query.include_contested {
                        contested.push(candidate);
                    }
                } else {
                    active.push(LoadedCandidate {
                        key: key.clone(),
                        session_id: None,
                        candidate,
                    });
                }
            }
            CandidateKind::RawEvent => {
                let Some(evt) = store.get_event(id)? else {
                    continue;
                };
                if query
                    .author_filter
                    .as_deref()
                    .is_some_and(|author| evt.author_id != author)
                {
                    continue;
                }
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
                    scope_uri: Some(evt.scope_uri),
                    content: evt.content_raw,
                    occurred_at: evt.occurred_at,
                    score: 0.0,
                    verification_status: evt.verification_status,
                    source_event_ids: Vec::new(),
                    supersedes_id: None,
                };
                active.push(LoadedCandidate {
                    key: key.clone(),
                    session_id,
                    candidate,
                });
            }
        }
    }

    Ok(HydratedCandidates {
        active,
        contested,
        superseded_source_events,
    })
}

pub(super) fn score_active_candidates(
    query_text: &str,
    has_dense: bool,
    signals: &HashMap<(String, CandidateKind), CandidateSignals>,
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
}

pub(super) fn apply_temporal_boost(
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

pub(super) fn score_contested_items(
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

pub(super) fn select_and_pack_candidates(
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

    PackedCandidates {
        raw_evidence,
        distilled_notes,
        contested_items,
        new_injected_ids,
    }
}

pub(super) fn load_recent_turns(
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
