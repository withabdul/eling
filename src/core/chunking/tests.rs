use super::*;

#[test]
fn formats_human_and_fts_date_tokens() {
    let human = format_human_date("2023-05-20T14:30:00Z").expect("valid date");
    assert!(human.contains("Saturday"));
    assert!(human.contains("May"));
    assert!(human.contains("2023-05-20"));

    let fts = format_fts_date_tokens("2023-05-20T14:30:00Z");
    assert!(fts.contains("2023-05-20"));
    assert!(fts.contains("May"));
    assert!(fts.contains("Saturday"));
}

#[test]
fn chunks_multi_turn_dialogue_with_user_digest_and_context_header() {
    let long_assistant = "Here is a detailed book recommendation list. ".repeat(45);
    let session = format!(
        "[2023-05-20T14:30:00Z]\n\
         User: Can you recommend sci-fi books similar to Dune?\n\
         Assistant: {long_assistant}\n\
         User: Thanks, I also adopted a golden retriever named Milo yesterday.\n\
         Assistant: Congratulations on adopting Milo!"
    );

    let chunks = chunk_event_content(&session, Some("2023-05-20T14:30:00Z"));
    assert!(chunks.len() >= 3);
    assert!(chunks.iter().any(|c| c.is_user_digest));
    assert!(chunks.iter().any(|c| c
        .text
        .contains("User (context): Can you recommend sci-fi books")));
    assert!(chunks
        .iter()
        .any(|c| c.is_user_digest && c.text.contains("Milo")));
    assert!(chunks.iter().all(|c| c.title.contains("May 20, 2023")));
    assert!(chunks.iter().all(|c| c.fts_text.contains("Saturday")));
}

#[test]
fn compact_embedding_chunks_are_bounded_and_date_agnostic() {
    let long_assistant = "Detailed gardening soil advice and tips. ".repeat(60);
    let session_a = format!(
        "[2023-05-20T14:30:00Z]\n\
         User: I love dark roast Ethiopian coffee.\n\
         Assistant: {long_assistant}\n\
         User: I brew with a V60."
    );
    let session_b = session_a.replace("2023-05-20T14:30:00Z", "2023-06-11T08:15:00Z");

    let chunks_a = chunk_event_for_embedding(&session_a);
    let chunks_b = chunk_event_for_embedding(&session_b);
    assert_eq!(chunks_a, chunks_b);
    assert!(chunks_a.len() <= 5);
    assert!(chunks_a
        .iter()
        .any(|c| c.is_user_digest && c.text.contains("Ethiopian coffee")));
}

#[test]
fn keeps_short_single_turn_event_as_single_chunk() {
    let chunks = chunk_event_content("SQLite WAL mode enabled", Some("2026-12-06T08:00:00Z"));
    assert_eq!(chunks.len(), 1);
    assert!(!chunks[0].is_user_digest);
    assert_eq!(chunks[0].text, "SQLite WAL mode enabled");
}

#[test]
fn strip_leading_iso_header_strips_only_valid_iso_and_handles_multibyte_utf8() {
    let emoji = "[🔥 2026-12-08]\nhello";
    let cjk = "[メモメモメモ]\nhello";
    let bracket_note = "[2026 roadmap]\nhello";
    let iso_dt = "[2026-12-08T10:00:00Z]\nhello";
    let iso_date = "[2026-12-08]\nhello";

    assert_eq!(strip_leading_iso_header(emoji), emoji);
    assert_eq!(strip_leading_iso_header(cjk), cjk);
    assert_eq!(strip_leading_iso_header(bracket_note), bracket_note);
    assert_eq!(strip_leading_iso_header(iso_dt), "hello");
    assert_eq!(strip_leading_iso_header(iso_date), "hello");

    let chunks = chunk_event_content(emoji, None);
    assert_eq!(chunks.len(), 1);
    assert!(chunks[0].text.contains("hello"));
}
