use std::collections::{BTreeSet, HashMap, HashSet};

use crate::core::domain::{
    cosine_similarity, now_iso8601, ItemType, MemoryItem, NewMemoryItem, RelationKind, ScopeUri,
    VerificationStatus,
};
use crate::core::error::{ElingError, Result};
use crate::core::similarity::{jaccard_similarity, meaningful_tokens};
use crate::http::llm::LlmConsolidationClient;
use crate::store::MemoryStore;

const FOLD_JACCARD_THRESHOLD: f64 = 0.40;
const FOLD_SEMANTIC_THRESHOLD: f64 = 0.82;
const FOLD_CONTENT_MAX_CHARS: usize = 600;

pub fn fold_episodic_notes(store: &MemoryStore) -> Result<usize> {
    fold_episodic_notes_with_options(store, None, false, FOLD_SEMANTIC_THRESHOLD)
}

pub fn fold_episodic_notes_with_options(
    store: &MemoryStore,
    llm: Option<&dyn LlmConsolidationClient>,
    use_semantic_clustering: bool,
    semantic_threshold: f64,
) -> Result<usize> {
    let notes = store.list_active_items_by_type_all_scopes(ItemType::EpisodicNote, 200)?;
    if notes.len() < 2 {
        return Ok(0);
    }

    let note_ids: Vec<String> = notes.iter().map(|n| n.id.clone()).collect();
    let vector_map = if use_semantic_clustering {
        store.get_item_vectors_for_ids(&note_ids)?
    } else {
        HashMap::new()
    };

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
        let clusters = cluster_day_bucket(
            bucket,
            &entity_map,
            &vector_map,
            use_semantic_clustering,
            semantic_threshold,
        );
        for (cluster_entities, cluster_items) in clusters {
            if cluster_items.len() < 2 {
                continue;
            }
            total_folded += fold_cluster(
                store,
                llm,
                &scope,
                &day_key,
                &now,
                cluster_entities,
                cluster_items,
            )?;
        }
    }

    Ok(total_folded)
}

type DayCluster = (HashSet<String>, Vec<MemoryItem>);

fn cluster_day_bucket(
    bucket: Vec<MemoryItem>,
    entity_map: &HashMap<String, HashSet<String>>,
    vector_map: &HashMap<String, Vec<f32>>,
    use_semantic_clustering: bool,
    semantic_threshold: f64,
) -> Vec<DayCluster> {
    let mut clusters: Vec<(HashSet<String>, HashSet<String>, Vec<MemoryItem>)> = Vec::new();
    for item in bucket {
        let tokens = meaningful_tokens(&item.content);
        let ents = entity_map.get(&item.id).cloned().unwrap_or_default();
        let item_vec = vector_map.get(&item.id);
        let matched_idx = clusters.iter().position(|(c_tokens, c_ents, c_items)| {
            let shared_entity = !ents.is_empty() && ents.iter().any(|e| c_ents.contains(e));
            let lexical_overlap = !tokens.is_empty()
                && jaccard_similarity(&tokens, c_tokens) >= FOLD_JACCARD_THRESHOLD;
            let semantic_overlap = use_semantic_clustering
                && item_vec.is_some_and(|v| {
                    c_items.iter().any(|other| {
                        vector_map
                            .get(&other.id)
                            .is_some_and(|ov| cosine_similarity(v, ov) >= semantic_threshold)
                    })
                });
            shared_entity || lexical_overlap || semantic_overlap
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
    clusters
        .into_iter()
        .map(|(_, ents, items)| (ents, items))
        .collect()
}

fn fold_cluster(
    store: &MemoryStore,
    llm: Option<&dyn LlmConsolidationClient>,
    scope: &ScopeUri,
    day_key: &str,
    now: &str,
    cluster_entities: HashSet<String>,
    cluster_items: Vec<MemoryItem>,
) -> Result<usize> {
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
            VerificationStatus::ToolVerified if best_verif == VerificationStatus::Unverified => {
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

    let llm_summary = llm
        .and_then(|client| client.summarize_cluster(day_key, &cluster_items).ok())
        .flatten();
    let body = llm_summary.unwrap_or_else(|| snippets.join(" ; "));
    let mut folded_content = format!(
        "[Folded {} notes on {}] {}",
        cluster_items.len(),
        day_key,
        body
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
    let folded_item = match store.insert_item(NewMemoryItem {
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
    }) {
        Ok(item) => item,
        Err(ElingError::InvalidInput(msg)) => {
            eprintln!("eling warning: skipping invalid folded episodic note: {msg}");
            return Ok(0);
        }
        Err(err) => return Err(err),
    };

    let folded = store.supersede_items(&old_ids, &folded_item.id, scope, now)?;
    for ent_id in cluster_entities {
        let _ = store.add_link(&folded_item.id, &ent_id, RelationKind::Mentions, scope);
    }
    Ok(folded)
}
