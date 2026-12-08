use super::{expand_query_terms, token_coverage_score};

#[test]
fn expand_query_terms_splits_identifiers_and_adds_synonyms() {
    let expanded = expand_query_terms("AuthService db").expect("expansion generated");
    assert!(expanded.contains("auth"));
    assert!(expanded.contains("service"));
    assert!(expanded.contains("database"));
    assert!(expanded.contains("sqlite"));
}

#[test]
fn token_coverage_score_measures_query_overlap() {
    let full = token_coverage_score("sqlite wal", "SQLite WAL mode enabled");
    let half = token_coverage_score("sqlite wal", "SQLite storage");
    assert!((full - 1.0).abs() < 1e-6);
    assert!((half - 0.5).abs() < 1e-6);
}
