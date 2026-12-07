use super::{expand_query_terms, extract_query_facets, token_coverage_score};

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

#[test]
fn decomposes_between_and_comparison_queries() {
    let facets = extract_query_facets(
        "How many days passed between my visit to the dentist and my trip to Seattle?",
    );
    assert_eq!(facets.len(), 2);
    assert!(facets[0].to_lowercase().contains("dentist"));
    assert!(facets[1].to_lowercase().contains("seattle"));
}

#[test]
fn decomposes_before_or_after_ordering_queries() {
    let facets =
        extract_query_facets("Did I finish reading Dune before or after buying my road bike?");
    assert_eq!(facets.len(), 2);
    assert!(facets[0].to_lowercase().contains("dune"));
    assert!(facets[1].to_lowercase().contains("road bike"));
}

#[test]
fn decomposes_comma_choice_single_token_options_with_shared_context() {
    let facets =
        extract_query_facets("Which seeds were started first, the tomatoes or the marigolds?");
    assert_eq!(facets.len(), 2);
    assert!(facets[0].to_lowercase().contains("seeds"));
    assert!(facets[0].to_lowercase().contains("tomatoes"));
    assert!(facets[1].to_lowercase().contains("seeds"));
    assert!(facets[1].to_lowercase().contains("marigolds"));
}

#[test]
fn decomposes_multiple_quoted_titles_into_distinct_facets() {
    let facets = extract_query_facets(
        "How many weeks in total did I spend on 'The Nightingale' and 'Sapiens' and 'The Power'?",
    );
    assert_eq!(facets.len(), 3);
    assert!(facets[0].contains("The Nightingale"));
    assert!(facets[1].contains("Sapiens"));
    assert!(facets[2].contains("The Power"));
}

#[test]
fn leaves_simple_single_topic_queries_unsplit() {
    let facets = extract_query_facets("What is my favorite Thai restaurant?");
    assert!(facets.is_empty());
}
