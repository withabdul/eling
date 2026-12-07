use chrono::{Duration, Utc};
use std::collections::{BTreeSet, HashMap, HashSet};

use crate::core::domain::{
    now_iso8601, ActorRole, ItemType, MemoryEvent, MemoryItem, NewMemoryItem, RelationKind,
    ScopeUri, VerificationStatus,
};
use crate::core::error::Result;
use crate::core::similarity::{jaccard_similarity, meaningful_tokens};
use crate::sleep::heuristic::{is_routine_tool_receipt, is_salient_episodic_note};
use crate::store::MemoryStore;

const FAILURE_CLUSTER_THRESHOLD: f64 = 0.45;
const FOLD_JACCARD_THRESHOLD: f64 = 0.40;
const FOLD_CONTENT_MAX_CHARS: usize = 600;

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

            store.insert_item(NewMemoryItem {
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
            })?;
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

pub fn fold_episodic_notes(store: &MemoryStore) -> Result<usize> {
    let notes = store.list_active_items_by_type_all_scopes(ItemType::EpisodicNote, 200)?;
    if notes.len() < 2 {
        return Ok(0);
    }

    let mut entity_map: HashMap<String, HashSet<String>> = HashMap::new();
    for note in &notes {
        let ents = store.list_entity_ids_for_item(&note.id)?;
        entity_map.insert(note.id.clone(), ents.into_iter().collect());
    }

    let mut buckets: HashMap<(ScopeUri, String), Vec<MemoryItem>> = HashMap::new();
    for note in notes {
        let day_key = note
            .valid_from
            .get(..10)
            .unwrap_or(&note.valid_from)
            .to_string();
        buckets
            .entry((note.scope_uri.clone(), day_key))
            .or_default()
            .push(note);
    }

    let mut total_folded = 0;
    let now = now_iso8601();

    for ((scope, day_key), bucket) in buckets {
        if bucket.len() < 2 {
            continue;
        }
        let mut clusters: Vec<(HashSet<String>, HashSet<String>, Vec<MemoryItem>)> = Vec::new();

        for item in bucket {
            let tokens = meaningful_tokens(&item.content);
            let ents = entity_map.get(&item.id).cloned().unwrap_or_default();
            let matched_idx = clusters.iter().position(|(c_tokens, c_ents, _)| {
                let shared_entity = !ents.is_empty() && ents.iter().any(|e| c_ents.contains(e));
                let lexical_overlap = !tokens.is_empty()
                    && jaccard_similarity(&tokens, c_tokens) >= FOLD_JACCARD_THRESHOLD;
                shared_entity || lexical_overlap
            });
            match matched_idx {
                Some(idx) => {
                    clusters[idx].0.extend(tokens);
                    clusters[idx].1.extend(ents);
                    clusters[idx].2.push(item);
                }
                None => clusters.push((tokens, ents, vec![item])),
            }
        }

        for (_, cluster_entities, cluster_items) in clusters {
            if cluster_items.len() < 2 {
                continue;
            }
            let mut merged_sources: BTreeSet<String> = BTreeSet::new();
            let mut snippets: Vec<String> = Vec::new();
            let mut best_verif = VerificationStatus::Unverified;
            let mut max_conf: f64 = 0.5;
            let mut latest_valid_from = String::new();
            let mut old_ids: Vec<String> = Vec::with_capacity(cluster_items.len());

            for item in &cluster_items {
                old_ids.push(item.id.clone());
                for src in &item.source_event_ids {
                    merged_sources.insert(src.clone());
                }
                let trimmed = item.content.trim().to_string();
                if !snippets.contains(&trimmed) {
                    snippets.push(trimmed);
                }
                match item.verification_status {
                    VerificationStatus::UserConfirmed => {
                        best_verif = VerificationStatus::UserConfirmed;
                    }
                    VerificationStatus::ToolVerified
                        if best_verif == VerificationStatus::Unverified =>
                    {
                        best_verif = VerificationStatus::ToolVerified;
                    }
                    _ => {}
                }
                if item.confidence > max_conf {
                    max_conf = item.confidence;
                }
                if item.valid_from > latest_valid_from {
                    latest_valid_from = item.valid_from.clone();
                }
            }

            let joined = snippets.join(" ; ");
            let mut folded_content = format!(
                "[Folded {} notes on {}] {}",
                cluster_items.len(),
                day_key,
                joined
            );
            if folded_content.chars().count() > FOLD_CONTENT_MAX_CHARS {
                folded_content = folded_content
                    .chars()
                    .take(FOLD_CONTENT_MAX_CHARS - 3)
                    .collect::<String>()
                    + "...";
            }

            let primary_author = cluster_items
                .last()
                .map(|i| i.author_id.clone())
                .unwrap_or_else(|| "me".to_string());
            let folded_item = store.insert_item(NewMemoryItem {
                item_type: ItemType::EpisodicNote,
                scope_uri: scope.clone(),
                author_id: primary_author,
                content: folded_content,
                source_event_ids: merged_sources.into_iter().collect(),
                valid_from: Some(latest_valid_from),
                valid_to: None,
                supersedes_id: None,
                confidence: max_conf.clamp(0.0, 1.0),
                verification_status: best_verif,
            })?;

            total_folded += store.supersede_items(&old_ids, &folded_item.id, &scope, &now)?;

            for ent_id in cluster_entities {
                let _ = store.add_link(&folded_item.id, &ent_id, RelationKind::Mentions, &scope);
            }
        }
    }

    Ok(total_folded)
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
