use std::collections::HashSet;

use crate::core::domain::{ItemType, ScopeUri};
use crate::core::error::Result;
use crate::store::MemoryStore;

const SUPERSEDE_JACCARD_THRESHOLD: f64 = 0.45;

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
    let existing = store.list_active_items_by_type(scope_uri, item_type, scan_limit)?;
    let new_tokens = meaningful_tokens(new_content);
    if new_tokens.len() < 2 {
        return Ok(None);
    }

    let mut best: Option<(String, f64)> = None;
    for item in existing {
        let old_tokens = meaningful_tokens(&item.content);
        let score = jaccard_similarity(&new_tokens, &old_tokens);
        if score >= SUPERSEDE_JACCARD_THRESHOLD && best.as_ref().is_none_or(|(_, s)| score > *s) {
            best = Some((item.id, score));
        }
    }
    Ok(best.map(|(id, _)| id))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meaningful_tokens_filters_english_and_indonesian_stopwords() {
        let tokens = meaningful_tokens("Always prefer dark editor theme dengan vim keybindings");
        assert!(!tokens.contains("always"));
        assert!(!tokens.contains("prefer"));
        assert!(tokens.contains("dark"));
        assert!(tokens.contains("editor"));
        assert!(tokens.contains("theme"));
        assert!(tokens.contains("keybindings"));
    }

    #[test]
    fn jaccard_similarity_detects_topic_overlap() {
        let old_tokens = meaningful_tokens("I prefer dark editor theme with vim keybindings");
        let new_tokens = meaningful_tokens("I prefer light editor theme with vim keybindings");
        assert!(jaccard_similarity(&old_tokens, &new_tokens) >= SUPERSEDE_JACCARD_THRESHOLD);
    }
}
