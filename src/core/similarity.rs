use std::collections::HashSet;

use crate::core::domain::{ItemType, MemoryItem, ScopeUri};
use crate::core::error::Result;
use crate::store::MemoryStore;

pub(super) const SUPERSEDE_JACCARD_THRESHOLD: f64 = 0.45;

const STOPWORDS: &[&str] = &[
    "the", "and", "for", "with", "that", "this", "from", "into", "always", "never", "use", "using",
    "dont", "prefer", "switched", "migrated", "decided", "selalu", "jangan", "pernah", "pakai",
    "gunakan", "saya", "aku", "lebih", "suka", "pindah", "ganti", "untuk", "yang", "sekarang",
];

pub fn find_supersede_candidate(
    store: &MemoryStore,
    scope_uri: &ScopeUri,
    item_type: ItemType,
    new_content: &str,
    scan_limit: usize,
) -> Result<Option<String>> {
    Ok(
        find_supersede_candidate_item(store, scope_uri, item_type, new_content, scan_limit)?
            .map(|item| item.id),
    )
}

pub fn find_supersede_candidate_item(
    store: &MemoryStore,
    scope_uri: &ScopeUri,
    item_type: ItemType,
    new_content: &str,
    scan_limit: usize,
) -> Result<Option<MemoryItem>> {
    let existing = store.list_active_items_by_type(scope_uri, item_type, scan_limit)?;
    let new_tokens = meaningful_tokens(new_content);
    if new_tokens.len() < 2 {
        return Ok(None);
    }

    let mut best: Option<(MemoryItem, f64)> = None;
    for item in existing {
        let old_tokens = meaningful_tokens(&item.content);
        let score = jaccard_similarity(&new_tokens, &old_tokens);
        if score >= SUPERSEDE_JACCARD_THRESHOLD && best.as_ref().is_none_or(|(_, s)| score > *s) {
            best = Some((item, score));
        }
    }
    Ok(best.map(|(item, _)| item))
}

pub fn meaningful_tokens(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .map(str::to_lowercase)
        .filter(|t| t.len() >= 3 && !STOPWORDS.contains(&t.as_str()))
        .collect()
}

pub fn jaccard_similarity(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let intersection = a.intersection(b).count();
    let union = a.union(b).count();
    (intersection as f64) / (union as f64)
}
