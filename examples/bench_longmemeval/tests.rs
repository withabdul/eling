use std::collections::HashSet;

use crate::dataset::{parse_longmem_date, truncate_utf8};
use crate::metrics::score_retrieval;

#[test]
fn parses_longmem_dates_to_iso8601() {
    assert_eq!(
        parse_longmem_date("2023/04/10 (Mon) 14:47", "00"),
        Some("2023-04-10T14:47:00Z".to_string())
    );
    assert_eq!(
        parse_longmem_date("2023/04/10 (Mon) 23:07", "59"),
        Some("2023-04-10T23:07:59Z".to_string())
    );
    assert_eq!(parse_longmem_date("invalid", "00"), None);
}

#[test]
fn truncates_utf8_on_char_boundary() {
    assert_eq!(truncate_utf8("halo dunia", 4), "halo");
    assert_eq!(truncate_utf8("αβγδ", 2), "αβ");
    assert_eq!(truncate_utf8("short", 20), "short");
}

#[test]
fn scores_multi_session_retrieval_metrics_correctly() {
    let ranked = vec![
        "s1".to_string(),
        "s2".to_string(),
        "s3".to_string(),
        "s4".to_string(),
        "s5".to_string(),
        "s6".to_string(),
    ];
    let gold: HashSet<&str> = ["s2", "s6"].into_iter().collect();
    let scores = score_retrieval(&ranked, &gold);

    assert!((scores.recall_any_5 - 1.0).abs() < 1e-9);
    assert!((scores.strict_all_5 - 0.0).abs() < 1e-9);
    assert!((scores.coverage_5 - 0.5).abs() < 1e-9);
    assert!((scores.strict_all_10 - 1.0).abs() < 1e-9);
    assert!(!scores.missed_any_50);
    assert!(!scores.missed_all_50);
    assert!(scores.ndcg_5 > 0.35 && scores.ndcg_5 < 0.45);
}
