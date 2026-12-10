use std::collections::{HashMap, HashSet};

use crate::core::domain::{cosine_similarity, ItemType, MemoryItem, ScopeUri, VerificationStatus};
use crate::core::error::Result;
use crate::store::MemoryStore;

pub fn semantic_dedup_items(store: &MemoryStore, similarity_threshold: f64) -> Result<usize> {
    let threshold = similarity_threshold.clamp(0.50, 0.999);
    let item_types = [
        ItemType::StandingRule,
        ItemType::Preference,
        ItemType::SemanticFact,
        ItemType::ProceduralSkill,
        ItemType::EpisodicNote,
    ];
    let mut deduped = 0usize;

    for item_type in item_types {
        let items = store.list_active_items_by_type_all_scopes(item_type, 250)?;
        if items.len() < 2 {
            continue;
        }
        let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
        let vectors = store.get_item_vectors_for_ids(&ids)?;
        if vectors.len() < 2 {
            continue;
        }

        let mut by_scope: HashMap<ScopeUri, Vec<MemoryItem>> = HashMap::new();
        for item in items {
            if vectors.contains_key(&item.id) {
                by_scope
                    .entry(item.scope_uri.clone())
                    .or_default()
                    .push(item);
            }
        }

        for (scope, group) in by_scope {
            if group.len() < 2 {
                continue;
            }
            let mut retired: HashSet<String> = HashSet::new();
            for i in 0..group.len() {
                if retired.contains(&group[i].id) {
                    continue;
                }
                let Some(vec_i) = vectors.get(&group[i].id) else {
                    continue;
                };
                for j in (i + 1)..group.len() {
                    if retired.contains(&group[j].id) {
                        continue;
                    }
                    let Some(vec_j) = vectors.get(&group[j].id) else {
                        continue;
                    };
                    if cosine_similarity(vec_i, vec_j) < threshold {
                        continue;
                    }
                    let (keeper, duplicate) = if prefer_first_item(&group[i], &group[j]) {
                        (&group[i], &group[j])
                    } else {
                        (&group[j], &group[i])
                    };
                    if store.merge_item_sources_and_supersede(&keeper.id, &duplicate.id, &scope)? {
                        retired.insert(duplicate.id.clone());
                        deduped += 1;
                        if duplicate.id == group[i].id {
                            break;
                        }
                    }
                }
            }
        }
    }

    Ok(deduped)
}

fn prefer_first_item(a: &MemoryItem, b: &MemoryItem) -> bool {
    let rank = |v: VerificationStatus| match v {
        VerificationStatus::UserConfirmed => 2,
        VerificationStatus::ToolVerified => 1,
        VerificationStatus::Unverified => 0,
    };
    let key_a = (
        rank(a.verification_status),
        a.reinforcement_count,
        a.valid_from.as_str(),
        a.created_at.as_str(),
    );
    let key_b = (
        rank(b.verification_status),
        b.reinforcement_count,
        b.valid_from.as_str(),
        b.created_at.as_str(),
    );
    if key_a != key_b {
        key_a > key_b
    } else {
        a.confidence >= b.confidence
    }
}
