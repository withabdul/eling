use super::*;

#[test]
fn build_safe_fts_query_filters_stopwords_and_preserves_late_keywords() {
    let q = build_safe_fts_query(
        "What did I mention I was thinking about doing on the weekend after I finished reading that book by Haruki Murakami?",
    )
    .expect("query generated");
    assert!(q.contains("\"Haruki\""));
    assert!(q.contains("\"Murakami\""));
    assert!(q.contains("\"weekend\""));
    assert!(!q.contains("\"the\""));
    assert!(!q.contains("\"about\""));
    assert!(!q.contains("\"What\""));
}

#[test]
fn build_phrase_fts_query_extracts_adjacent_content_bigrams() {
    let q = build_phrase_fts_query(
        "Which book by Haruki Murakami did I read at the coffee shop in May?",
    )
    .expect("phrases generated");
    assert!(q.contains("\"haruki murakami\""));
    assert!(q.contains("\"coffee shop\""));
}
