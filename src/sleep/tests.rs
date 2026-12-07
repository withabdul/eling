use super::{anchor_relative_dates, passes_admission_gate};

#[test]
fn admission_gate_filters_short_or_trivial_chitchat() {
    assert!(!passes_admission_gate("ok"));
    assert!(!passes_admission_gate("terima kasih"));
    assert!(!passes_admission_gate("two words"));
    assert!(passes_admission_gate("We migrated storage to SQLite WAL"));
}

#[test]
fn anchor_relative_dates_appends_iso_references() {
    let out = anchor_relative_dates(
        "Kemarin deploy staging dan besok deploy prod",
        "2026-12-06T08:00:00Z",
    );
    assert!(out.contains("[ref:yesterday=2026-12-05]"));
    assert!(out.contains("[ref:tomorrow=2026-12-07]"));
}
