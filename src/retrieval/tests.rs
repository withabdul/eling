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

#[test]
fn raw_slot_limit_caps_raw_events_without_spilling_into_distilled_notes() {
    use std::collections::HashSet;

    use crate::core::domain::{
        CandidateKind, ItemType, RecallQuery, ScopeUri, ScoredCandidate, VerificationStatus,
    };
    use crate::retrieval::scoring::{select_and_pack_candidates, LoadedCandidate};

    let scope = ScopeUri::default_personal("eling");
    let mut query = RecallQuery::new("deploy", scope.clone());
    query.limit = 5;
    query.raw_slot_limit = 2;

    let make_candidate =
        |id: &str, kind: CandidateKind, content: &str, score: f64| LoadedCandidate {
            key: (id.to_string(), kind),
            session_id: Some(format!("s-{id}")),
            candidate: ScoredCandidate {
                id: id.to_string(),
                kind,
                item_type: (kind == CandidateKind::CuratedItem).then_some(ItemType::SemanticFact),
                status: None,
                scope_uri: Some(scope.clone()),
                author_id: Some("me".to_string()),
                content: content.to_string(),
                occurred_at: format!("2026-12-08T00:00:0{id}Z"),
                verification_status: VerificationStatus::Unverified,
                source_event_ids: Vec::new(),
                supersedes_id: None,
                score,
            },
        };

    let loaded = vec![
        make_candidate(
            "1",
            CandidateKind::RawEvent,
            "alpha cluster deployment log",
            0.99,
        ),
        make_candidate(
            "2",
            CandidateKind::RawEvent,
            "beta router migration output",
            0.95,
        ),
        make_candidate(
            "3",
            CandidateKind::RawEvent,
            "gamma cache warmup trace",
            0.91,
        ),
        make_candidate(
            "4",
            CandidateKind::RawEvent,
            "delta queue drain report",
            0.88,
        ),
        make_candidate(
            "5",
            CandidateKind::CuratedItem,
            "Production runs on Rust binary",
            0.70,
        ),
    ];

    let packed = select_and_pack_candidates(&query, loaded, Vec::new(), &HashSet::new());
    assert_eq!(packed.raw_evidence.len(), 2);
    assert!(packed
        .raw_evidence
        .iter()
        .all(|c| c.kind == CandidateKind::RawEvent));
    assert_eq!(packed.distilled_notes.len(), 1);
    assert!(packed
        .distilled_notes
        .iter()
        .all(|c| c.kind == CandidateKind::CuratedItem));
    assert_eq!(packed.distilled_notes[0].id, "5");
}
