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

#[test]
fn focus_keeps_all_user_turns_and_selects_relevant_assistant_turns() {
    use crate::core::domain::{
        CandidateKind, RecallResult, ScopeUri, ScoredCandidate, VerificationStatus,
    };
    use crate::retrieval::{focus_recall_result, ContextFocusConfig};

    let scope = ScopeUri::default_personal("eling");
    let filler = "verbose generic boilerplate explanation ".repeat(20);
    let long_dialogue = format!(
        "[2026-01-10T10:00:00Z]\n\
         User: I adopted a golden retriever named Max last week.\n\
         Assistant: {filler} Congratulations on getting a puppy.\n\
         User: Can you recommend a boutique hotel in Kyoto?\n\
         Assistant: {filler} I recommend Hotel Kanra near Gojo Station in Kyoto.\n\
         User: Also remind me about pasta recipes later.\n\
         Assistant: {filler} Classic carbonara uses guanciale and pecorino."
    );
    let non_dialogue = format!(
        "[TOOL_ERROR] cargo clippy failed on src/retrieval/focus.rs {}",
        "trace ".repeat(260)
    );
    let short_dialogue = "User: Which DB?\nAssistant: SQLite in WAL mode.".to_string();

    let make_raw = |id: &str, occurred_at: &str, score: f64, content: String| ScoredCandidate {
        id: id.to_string(),
        kind: CandidateKind::RawEvent,
        item_type: None,
        status: None,
        author_id: Some("session".to_string()),
        scope_uri: Some(scope.clone()),
        content,
        occurred_at: occurred_at.to_string(),
        score,
        verification_status: VerificationStatus::Unverified,
        source_event_ids: Vec::new(),
        supersedes_id: None,
    };

    let recalled = RecallResult {
        standing_rules: Vec::new(),
        raw_evidence: vec![
            make_raw("s1", "2026-01-10T10:00:00Z", 0.9, long_dialogue.clone()),
            make_raw("s2", "2026-01-11T10:00:00Z", 0.7, non_dialogue.clone()),
            make_raw("s3", "2026-01-12T10:00:00Z", 0.6, short_dialogue.clone()),
        ],
        distilled_notes: Vec::new(),
        contested_items: Vec::new(),
        recent_turns: Vec::new(),
        new_injected_ids: Vec::new(),
    };

    let focused = focus_recall_result(
        "What hotel in Kyoto did you recommend?",
        &recalled,
        ContextFocusConfig {
            enabled: true,
            max_assistant_turns: 1,
            max_context_chars: 0,
            min_dialogue_chars: 1_200,
        },
    );

    let focused_s1 = &focused.raw_evidence[0].content;
    assert!(focused_s1.starts_with("[2026-01-10T10:00:00Z]\n"));
    assert!(focused_s1.contains("User: I adopted a golden retriever named Max last week."));
    assert!(focused_s1.contains("User: Can you recommend a boutique hotel in Kyoto?"));
    assert!(focused_s1.contains("User: Also remind me about pasta recipes later."));
    assert!(focused_s1.contains("Hotel Kanra"));
    assert!(!focused_s1.contains("guanciale"));
    assert!(!focused_s1.contains("Congratulations on getting a puppy"));
    assert_eq!(focused.raw_evidence[1].content, non_dialogue);
    assert_eq!(focused.raw_evidence[2].content, short_dialogue);

    let disabled = focus_recall_result(
        "What hotel in Kyoto did you recommend?",
        &recalled,
        ContextFocusConfig::disabled(),
    );
    assert_eq!(disabled.raw_evidence[0].content, long_dialogue);
}

#[test]
fn focus_uses_preceding_user_turn_and_respects_char_budget() {
    use crate::core::domain::{
        CandidateKind, RecallResult, ScopeUri, ScoredCandidate, VerificationStatus,
    };
    use crate::retrieval::{focus_recall_result, render_context_blocks, ContextFocusConfig};

    let scope = ScopeUri::default_personal("eling");
    let pad = "padding words ".repeat(40);
    let dialogue = format!(
        "User: Suggest a classic sci-fi novel for my flight.\n\
         Assistant: Try Dune by Frank Herbert. {pad}\n\
         User: What is the weather like in autumn?\n\
         Assistant: Leaves change colors and temperatures drop. {pad}\n\
         User: Give me a morning stretch routine.\n\
         Assistant: Start with neck rolls and shoulder shrugs. {pad}"
    );

    let recalled = RecallResult {
        standing_rules: Vec::new(),
        raw_evidence: vec![ScoredCandidate {
            id: "s1".to_string(),
            kind: CandidateKind::RawEvent,
            item_type: None,
            status: None,
            author_id: Some("session".to_string()),
            scope_uri: Some(scope),
            content: dialogue,
            occurred_at: "2026-02-01T08:00:00Z".to_string(),
            score: 0.9,
            verification_status: VerificationStatus::Unverified,
            source_event_ids: Vec::new(),
            supersedes_id: None,
        }],
        distilled_notes: Vec::new(),
        contested_items: Vec::new(),
        recent_turns: Vec::new(),
        new_injected_ids: Vec::new(),
    };

    let focused = focus_recall_result(
        "Which sci-fi novel did you suggest for my flight?",
        &recalled,
        ContextFocusConfig {
            enabled: true,
            max_assistant_turns: 8,
            max_context_chars: 1_450,
            min_dialogue_chars: 500,
        },
    );

    let content = &focused.raw_evidence[0].content;
    assert!(content.contains("Dune by Frank Herbert"));
    assert!(!content.contains("shoulder shrugs"));
    let rendered = render_context_blocks(&focused, true);
    assert!(rendered.chars().count() <= 1_450);
}
