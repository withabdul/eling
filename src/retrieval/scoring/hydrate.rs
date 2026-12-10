use std::collections::{HashMap, HashSet};

use crate::core::domain::{CandidateKind, ItemStatus, MemoryItem, RecallQuery, ScoredCandidate};
use crate::core::error::Result;
use crate::retrieval::gather::CandidateSignals;
use crate::store::MemoryStore;

pub(in crate::retrieval) struct LoadedCandidate {
    pub(in crate::retrieval) key: (String, CandidateKind),
    pub(in crate::retrieval) session_id: Option<String>,
    pub(in crate::retrieval) candidate: ScoredCandidate,
}

pub(in crate::retrieval) struct HydratedCandidates {
    pub(in crate::retrieval) active: Vec<LoadedCandidate>,
    pub(in crate::retrieval) contested: Vec<ScoredCandidate>,
    pub(in crate::retrieval) superseded_source_events: HashSet<String>,
}

pub(in crate::retrieval) fn hydrate_candidates(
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
