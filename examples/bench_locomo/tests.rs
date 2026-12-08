use std::collections::{HashMap, HashSet};

use crate::dataset::{parse_locomo_date, resolve_evidence_sessions};
use crate::metrics::score_retrieval;

#[test]
fn parses_locomo_timestamps_to_iso8601() {
    assert_eq!(
        parse_locomo_date("1:56 pm on 8 May, 2023").as_deref(),
        Some("2023-05-08T13:56:00Z")
    );
    assert_eq!(
        parse_locomo_date("12:05 am on 20 January, 2023").as_deref(),
        Some("2023-01-20T00:05:00Z")
    );
    assert_eq!(
        parse_locomo_date("12:30 pm on 3 December, 2023").as_deref(),
        Some("2023-12-03T12:30:00Z")
    );
    assert_eq!(
        parse_locomo_date("15 February, 2023").as_deref(),
        Some("2023-02-15T00:00:00Z")
    );
}

#[test]
fn resolves_semicolon_and_comma_separated_evidence_ids() {
    let mut map = HashMap::new();
    map.insert("D1:2".to_string(), "session_1".to_string());
    map.insert("D4:9".to_string(), "session_4".to_string());

    let evidence = vec!["D1:2; D4:9".to_string(), "D7:3, D1:2".to_string()];
    let sessions = resolve_evidence_sessions(&evidence, &map);
    assert_eq!(sessions, vec!["session_1", "session_4", "session_7"]);
}

#[test]
fn scores_session_retrieval_metrics() {
    let ranked = vec![
        "session_2".to_string(),
        "session_1".to_string(),
        "session_5".to_string(),
    ];
    let gold: HashSet<&str> = ["session_1", "session_5"].into_iter().collect();
    let scores = score_retrieval(&ranked, &gold);
    assert!((scores.recall_any_5 - 1.0).abs() < 1e-9);
    assert!((scores.strict_all_5 - 1.0).abs() < 1e-9);
    assert!((scores.coverage_5 - 1.0).abs() < 1e-9);
    assert!(!scores.missed_any_50);
    assert!(!scores.missed_all_50);
}
