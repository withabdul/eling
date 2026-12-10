mod dedup;
mod folding;

use chrono::{Duration, Utc};
use std::collections::{HashMap, HashSet};

use crate::core::domain::{
    ActorRole, ItemType, MemoryEvent, MemoryItem, NewMemoryItem, ScopeUri, VerificationStatus,
};
use crate::core::error::{ElingError, Result};
use crate::core::similarity::{jaccard_similarity, meaningful_tokens};
use crate::sleep::heuristic::{is_routine_tool_receipt, is_salient_episodic_note};
use crate::store::MemoryStore;

pub use dedup::semantic_dedup_items;
pub use folding::{fold_episodic_notes, fold_episodic_notes_with_options};

const FAILURE_CLUSTER_THRESHOLD: f64 = 0.45;

pub fn cluster_and_prune_tool_failures(store: &MemoryStore) -> Result<(usize, usize)> {
    let failures = store.list_events_by_role(ActorRole::ToolError, 200)?;
    if failures.len() < 2 {
        return Ok((0, 0));
    }

    let mut by_scope: HashMap<ScopeUri, Vec<MemoryEvent>> = HashMap::new();
    for evt in failures {
        by_scope.entry(evt.scope_uri.clone()).or_default().push(evt);
    }

    let mut distilled_count = 0;
    let mut pruned_count = 0;

    for (scope, events) in by_scope {
        let mut clusters: Vec<(HashSet<String>, Vec<MemoryEvent>)> = Vec::new();
        for evt in events {
            let tokens = meaningful_tokens(&evt.content_raw);
            let matched_idx = clusters.iter().position(|(rep_tokens, _)| {
                !tokens.is_empty()
                    && jaccard_similarity(&tokens, rep_tokens) >= FAILURE_CLUSTER_THRESHOLD
            });
            match matched_idx {
                Some(idx) => clusters[idx].1.push(evt),
                None => clusters.push((tokens, vec![evt])),
            }
        }

        let existing_skills =
            store.list_active_items_by_type(&scope, ItemType::ProceduralSkill, 100)?;

        for (_, cluster) in clusters {
            if cluster.len() < 2 {
                continue;
            }
            let Some(latest) = cluster.last() else {
                continue;
            };
            let rule_text = format!(
                "Avoid repeated failure ({}x): {}",
                cluster.len(),
                latest.content_raw.trim()
            );
            let rule_tokens = meaningful_tokens(&rule_text);
            let supersedes_id = existing_skills
                .iter()
                .find(|skill| {
                    let old_tokens = meaningful_tokens(&skill.content);
                    jaccard_similarity(&rule_tokens, &old_tokens) >= 0.60
                })
                .map(|skill| skill.id.clone());

            match store.insert_item(NewMemoryItem {
                item_type: ItemType::ProceduralSkill,
                scope_uri: scope.clone(),
                author_id: latest.author_id.clone(),
                content: rule_text,
                source_event_ids: vec![latest.id.clone()],
                valid_from: Some(latest.occurred_at.clone()),
                valid_to: None,
                supersedes_id,
                confidence: 0.92,
                verification_status: VerificationStatus::ToolVerified,
            }) {
                Ok(_) => {}
                Err(ElingError::InvalidInput(msg)) => {
                    eprintln!("eling warning: skipping invalid failure skill item: {msg}");
                    continue;
                }
                Err(err) => return Err(err),
            }
            distilled_count += 1;

            let prune_ids: Vec<String> = cluster
                .iter()
                .take(cluster.len() - 1)
                .map(|e| e.id.clone())
                .collect();
            pruned_count += store.prune_events_by_ids(&prune_ids)?;
        }
    }

    Ok((distilled_count, pruned_count))
}

pub fn prune_noisy_episodic_notes(store: &MemoryStore) -> Result<usize> {
    let notes = store.list_active_items_by_type_all_scopes(ItemType::EpisodicNote, 500)?;
    if notes.is_empty() {
        return Ok(0);
    }
    let noise_ids: Vec<String> = notes
        .into_iter()
        .filter(is_noisy_episodic_item)
        .map(|item| item.id)
        .collect();
    store.purge_items_by_ids(&noise_ids)
}

fn is_noisy_episodic_item(item: &MemoryItem) -> bool {
    if item.verification_status == VerificationStatus::UserConfirmed {
        return false;
    }
    if is_routine_tool_receipt(&item.content) {
        return true;
    }
    if item.verification_status == VerificationStatus::ToolVerified {
        return false;
    }
    let body = strip_folded_prefixes(&item.content);
    !is_salient_episodic_note(body, false)
}

fn strip_folded_prefixes(mut text: &str) -> &str {
    loop {
        let trimmed = text.trim_start();
        if let Some(rest) = trimmed.strip_prefix("[Folded ") {
            if let Some(close_idx) = rest.find(']') {
                text = &rest[close_idx + 1..];
                continue;
            }
        }
        return trimmed;
    }
}

pub fn apply_decay(
    store: &MemoryStore,
    decay_after_days: i64,
    decay_factor: f64,
    archive_threshold: f64,
) -> Result<usize> {
    if decay_after_days <= 0 {
        return Ok(0);
    }
    let cutoff = (Utc::now() - Duration::days(decay_after_days))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    store.decay_stale_items(&cutoff, decay_factor, archive_threshold)
}
