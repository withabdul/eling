use super::*;

#[test]
fn resolves_relative_weeks_ago_against_as_of() {
    let intent = parse_temporal_intent(
        "What restaurant did I visit two weeks ago?",
        Some("2023-05-20T12:00:00Z"),
    );
    assert!(!intent.windows.is_empty());

    let exact = temporal_alignment_score(
        &intent,
        "2023-05-06T18:00:00Z",
        Some("2023-05-20T12:00:00Z"),
        "Visited an Italian restaurant",
    );
    let distant = temporal_alignment_score(
        &intent,
        "2023-02-01T18:00:00Z",
        Some("2023-05-20T12:00:00Z"),
        "Visited another place",
    );
    assert!(exact > 0.9);
    assert!(distant < 0.05);
}

#[test]
fn ignores_modal_may_and_matches_in_may() {
    let modal = parse_temporal_intent("I may visit Paris soon", Some("2023-05-20T12:00:00Z"));
    assert!(modal.windows.is_empty());

    let month = parse_temporal_intent(
        "What book did I finish in May?",
        Some("2023-06-10T12:00:00Z"),
    );
    assert!(!month.windows.is_empty());
    let in_may = temporal_alignment_score(
        &month,
        "2023-05-15T10:00:00Z",
        Some("2023-06-10T12:00:00Z"),
        "Finished Dune",
    );
    assert!((in_may - 1.0).abs() < 1e-6);
}

#[test]
fn resolves_indonesian_relative_dates_and_weekdays() {
    let two_weeks = parse_temporal_intent(
        "Apa yang aku kerjakan 2 minggu yang lalu?",
        Some("2026-12-07T09:00:00Z"),
    );
    assert_eq!(two_weeks.windows.len(), 1);
    assert!(two_weeks.target_weekdays.is_empty());

    let match_2w = temporal_alignment_score(
        &two_weeks,
        "2026-11-23T10:00:00Z",
        Some("2026-12-07T09:00:00Z"),
        "Refactor retrieval pipeline",
    );
    let match_1w = temporal_alignment_score(
        &two_weeks,
        "2026-11-30T10:00:00Z",
        Some("2026-12-07T09:00:00Z"),
        "Other task",
    );
    assert!(match_2w > 0.9);
    assert!(match_2w > match_1w);

    let sunday = parse_temporal_intent(
        "Catatan hari minggu di bulan Mei",
        Some("2026-06-10T12:00:00Z"),
    );
    assert!(sunday.target_weekdays.contains(&Weekday::Sun));
    assert!(!sunday.windows.is_empty());
}
