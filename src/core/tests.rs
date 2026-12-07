use std::path::Path;

use super::domain::{cosine_similarity, normalize_vector, ScopeUri};
use super::similarity::{jaccard_similarity, meaningful_tokens, SUPERSEDE_JACCARD_THRESHOLD};

#[test]
fn scope_uri_sql_like_pattern_matches_hierarchy_and_escapes_wildcards() {
    let parent = ScopeUri::parse("org:acme/proj:my_core").expect("valid scope");
    assert_eq!(parent.sql_like_pattern(), r"org:acme/proj:my\_core/%");

    let wildcard = ScopeUri::parse("user:me/proj:*").expect("valid wildcard");
    assert_eq!(wildcard.sql_like_pattern(), "user:me/proj:%");

    let child = ScopeUri::parse("org:acme/proj:my_core/agent:1").expect("valid child");
    let sibling = ScopeUri::parse("org:acme/proj:my_core2").expect("valid sibling");
    assert!(parent.matches(&child));
    assert!(!parent.matches(&sibling));
}

#[test]
fn scope_uri_from_path_or_default_uses_leaf_directory() {
    let derived = ScopeUri::from_path_or_default(Some(Path::new("/work/My Project")));
    assert_eq!(derived.as_str(), "user:me/proj:my-project");
    assert_eq!(
        ScopeUri::from_path_or_default(None).as_str(),
        "user:me/proj:default"
    );
}

#[test]
fn cosine_similarity_rejects_mismatched_dimensions() {
    let a = [1.0_f32, 0.0, 0.0];
    let b = [1.0_f32, 0.0];
    assert_eq!(cosine_similarity(&a, &b), 0.0);
    assert!((cosine_similarity(&a, &a) - 1.0).abs() < 1e-6);
}

#[test]
fn normalize_vector_truncates_and_normalizes() {
    let out = normalize_vector(&[3.0, 4.0, 100.0], Some(2));
    assert_eq!(out.len(), 2);
    assert!((out[0] - 0.6).abs() < 1e-6);
    assert!((out[1] - 0.8).abs() < 1e-6);
}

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
