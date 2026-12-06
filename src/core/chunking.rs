use crate::core::domain::parse_iso8601;

const TARGET_CHUNK_CHARS: usize = 1_100;
const MAX_CHUNK_CHARS: usize = 1_350;
const MIN_MERGE_CHARS: usize = 420;
const OVERLAP_CHARS: usize = 160;
const USER_CONTEXT_PREVIEW_CHARS: usize = 220;
const MAX_CHUNKS_PER_EVENT: usize = 24;

const EMBED_USER_CHUNK_CHARS: usize = 1_000;
const EMBED_EXCHANGE_CHUNK_CHARS: usize = 900;
const EMBED_ASSISTANT_HEAD_CHARS: usize = 280;
const EMBED_ASSISTANT_TAIL_CHARS: usize = 140;
const EMBED_USER_MAX_IN_EXCHANGE: usize = 450;
const EMBED_MAX_USER_CHUNKS: usize = 2;
const EMBED_MAX_EXCHANGE_CHUNKS: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventChunk {
    pub chunk_index: usize,
    pub title: String,
    pub text: String,
    pub fts_text: String,
    pub is_user_digest: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TurnRole {
    User,
    Assistant,
    Other,
}

#[derive(Debug, Clone)]
struct ParsedTurn {
    role: TurnRole,
    label: String,
    body: String,
}

pub fn format_human_date(iso: &str) -> Option<String> {
    let dt = parse_iso8601(iso)?;
    Some(dt.format("%A, %B %-d, %Y (%Y-%m-%d)").to_string())
}

pub fn format_fts_date_tokens(iso: &str) -> String {
    match parse_iso8601(iso) {
        Some(dt) => dt.format("%Y-%m-%d %Y %B %b %A").to_string(),
        None => String::new(),
    }
}

pub fn chunk_event_content(content: &str, occurred_at: Option<&str>) -> Vec<EventChunk> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let human_date = occurred_at.and_then(format_human_date);
    let fts_date = occurred_at.map(format_fts_date_tokens).unwrap_or_default();
    let base_title = match human_date {
        Some(ref d) => format!("Session on {d}"),
        None => "Memory record".to_string(),
    };
    let user_title = match human_date {
        Some(ref d) => format!("User statements on {d}"),
        None => "User statements".to_string(),
    };

    let stripped = strip_leading_iso_header(trimmed);
    let turns = parse_dialogue_turns(stripped);

    let mut raw_chunks: Vec<(String, String, bool)> = Vec::new();

    if turns.len() >= 2 {
        let pairs = group_turns_into_exchanges(&turns);
        let exchange_bodies = pack_exchanges_into_chunks(&pairs);
        for body in exchange_bodies {
            raw_chunks.push((base_title.clone(), body, false));
        }

        let user_chars: usize = turns
            .iter()
            .filter(|t| t.role == TurnRole::User)
            .map(|t| t.body.chars().count())
            .sum();
        let total_chars: usize = turns.iter().map(|t| t.body.chars().count()).sum();
        let user_ratio = if total_chars > 0 {
            (user_chars as f64) / (total_chars as f64)
        } else {
            1.0
        };
        if user_chars >= 20 && user_ratio < 0.65 {
            let user_combined = turns
                .iter()
                .filter(|t| t.role == TurnRole::User)
                .map(|t| format!("User: {}", t.body.trim()))
                .collect::<Vec<_>>()
                .join("\n");
            for slice in split_long_text(&user_combined, TARGET_CHUNK_CHARS, OVERLAP_CHARS) {
                raw_chunks.push((user_title.clone(), slice, true));
            }
        }
    } else if stripped.chars().count() <= MAX_CHUNK_CHARS {
        raw_chunks.push((base_title, stripped.to_string(), false));
    } else {
        for slice in split_long_text(stripped, TARGET_CHUNK_CHARS, OVERLAP_CHARS) {
            raw_chunks.push((base_title.clone(), slice, false));
        }
    }

    if raw_chunks.len() > MAX_CHUNKS_PER_EVENT {
        let mut kept_regular = Vec::new();
        let mut kept_digest = Vec::new();
        for item in raw_chunks {
            if item.2 {
                kept_digest.push(item);
            } else {
                kept_regular.push(item);
            }
        }
        let digest_budget = kept_digest.len().min(4);
        let regular_budget = MAX_CHUNKS_PER_EVENT.saturating_sub(digest_budget);
        kept_regular.truncate(regular_budget);
        kept_digest.truncate(digest_budget);
        kept_regular.extend(kept_digest);
        raw_chunks = kept_regular;
    }

    raw_chunks
        .into_iter()
        .enumerate()
        .map(|(idx, (title, text, is_user_digest))| {
            let fts_text = if fts_date.is_empty() {
                text.clone()
            } else {
                format!("{text}\n{fts_date}")
            };
            EventChunk {
                chunk_index: idx,
                title,
                text,
                fts_text,
                is_user_digest,
            }
        })
        .collect()
}

pub fn chunk_event_for_embedding(content: &str) -> Vec<EventChunk> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let stripped = strip_leading_iso_header(trimmed);
    let turns = parse_dialogue_turns(stripped);
    let mut raw_chunks: Vec<(String, String, bool)> = Vec::new();

    if turns.len() >= 2 {
        let user_combined = turns
            .iter()
            .filter(|t| t.role == TurnRole::User)
            .map(|t| format!("User: {}", t.body.trim()))
            .collect::<Vec<_>>()
            .join("\n");
        if !user_combined.trim().is_empty() {
            let user_slices = split_long_text(&user_combined, EMBED_USER_CHUNK_CHARS, 120);
            for slice in user_slices.into_iter().take(EMBED_MAX_USER_CHUNKS) {
                raw_chunks.push(("User statements".to_string(), slice, true));
            }
        }

        let compact_exchanges: Vec<String> = turns
            .iter()
            .map(|t| match t.role {
                TurnRole::User => {
                    format!(
                        "User: {}",
                        truncate_on_word(&t.body, EMBED_USER_MAX_IN_EXCHANGE)
                    )
                }
                TurnRole::Assistant => {
                    format!("Assistant: {}", compact_assistant_turn(&t.body))
                }
                TurnRole::Other => truncate_on_word(&t.body, EMBED_USER_MAX_IN_EXCHANGE),
            })
            .collect();

        let compact_doc = compact_exchanges.join("\n");
        let exchange_slices = split_long_text(&compact_doc, EMBED_EXCHANGE_CHUNK_CHARS, 120);
        let selected_exchanges = sample_even_slices(exchange_slices, EMBED_MAX_EXCHANGE_CHUNKS);
        for slice in selected_exchanges {
            raw_chunks.push(("Conversation".to_string(), slice, false));
        }
    } else if stripped.chars().count() <= EMBED_USER_CHUNK_CHARS {
        raw_chunks.push(("Memory".to_string(), stripped.to_string(), false));
    } else {
        let slices = split_long_text(stripped, EMBED_EXCHANGE_CHUNK_CHARS, 120);
        for slice in sample_even_slices(slices, EMBED_MAX_EXCHANGE_CHUNKS) {
            raw_chunks.push(("Memory".to_string(), slice, false));
        }
    }

    raw_chunks
        .into_iter()
        .enumerate()
        .map(|(idx, (title, text, is_user_digest))| EventChunk {
            chunk_index: idx,
            title,
            fts_text: text.clone(),
            text,
            is_user_digest,
        })
        .collect()
}

fn compact_assistant_turn(body: &str) -> String {
    let trimmed = body.trim();
    let total = trimmed.chars().count();
    let limit = EMBED_ASSISTANT_HEAD_CHARS + EMBED_ASSISTANT_TAIL_CHARS + 16;
    if total <= limit {
        return trimmed.to_string();
    }
    let head = truncate_on_word(trimmed, EMBED_ASSISTANT_HEAD_CHARS);
    let tail_start = trimmed
        .char_indices()
        .nth(total.saturating_sub(EMBED_ASSISTANT_TAIL_CHARS))
        .map(|(b, _)| b)
        .unwrap_or(0);
    let tail_raw = &trimmed[tail_start..];
    let tail = match tail_raw.find(' ') {
        Some(pos) if pos < tail_raw.len() / 2 => tail_raw[pos + 1..].trim(),
        _ => tail_raw.trim(),
    };
    format!("{head} ... {tail}")
}

fn sample_even_slices(slices: Vec<String>, max_count: usize) -> Vec<String> {
    if slices.len() <= max_count || max_count == 0 {
        return slices;
    }
    if max_count == 1 {
        return vec![slices[0].clone()];
    }
    let last = slices.len() - 1;
    let mut out = Vec::with_capacity(max_count);
    for i in 0..max_count {
        let idx = (i * last) / (max_count - 1);
        out.push(slices[idx].clone());
    }
    out
}

fn strip_leading_iso_header(text: &str) -> &str {
    if let Some(first_newline) = text.find('\n') {
        let first_line = text[..first_newline].trim();
        if first_line.starts_with('[')
            && first_line.ends_with(']')
            && first_line.len() >= 12
            && first_line[1..5].bytes().all(|b| b.is_ascii_digit())
        {
            return text[first_newline + 1..].trim();
        }
    }
    text
}

fn parse_dialogue_turns(text: &str) -> Vec<ParsedTurn> {
    let mut turns: Vec<ParsedTurn> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim_end();
        if let Some((role, label, rest)) = detect_turn_prefix(trimmed) {
            turns.push(ParsedTurn {
                role,
                label: label.to_string(),
                body: rest.trim().to_string(),
            });
        } else if let Some(last) = turns.last_mut() {
            if !last.body.is_empty() {
                last.body.push('\n');
            }
            last.body.push_str(trimmed);
        } else if !trimmed.trim().is_empty() {
            turns.push(ParsedTurn {
                role: TurnRole::Other,
                label: String::new(),
                body: trimmed.to_string(),
            });
        }
    }
    turns.retain(|t| !t.body.trim().is_empty());
    let dialogue_count = turns
        .iter()
        .filter(|t| matches!(t.role, TurnRole::User | TurnRole::Assistant))
        .count();
    if dialogue_count < 2 {
        return Vec::new();
    }
    turns
}

fn detect_turn_prefix(line: &str) -> Option<(TurnRole, &'static str, &str)> {
    let trimmed = line.trim_start();
    for (prefix, role, canonical) in [
        ("User:", TurnRole::User, "User"),
        ("user:", TurnRole::User, "User"),
        ("USER:", TurnRole::User, "User"),
        ("Assistant:", TurnRole::Assistant, "Assistant"),
        ("assistant:", TurnRole::Assistant, "Assistant"),
        ("ASSISTANT:", TurnRole::Assistant, "Assistant"),
    ] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return Some((role, canonical, rest));
        }
    }
    None
}

struct TurnExchange {
    user_preview: Option<String>,
    rendered_turns: Vec<String>,
}

fn group_turns_into_exchanges(turns: &[ParsedTurn]) -> Vec<TurnExchange> {
    let mut exchanges: Vec<TurnExchange> = Vec::new();
    let mut idx = 0;
    while idx < turns.len() {
        let current = &turns[idx];
        let mut rendered_turns = vec![format_turn(current)];
        let user_preview = if current.role == TurnRole::User {
            Some(truncate_on_word(&current.body, USER_CONTEXT_PREVIEW_CHARS))
        } else {
            None
        };
        idx += 1;

        if current.role == TurnRole::User {
            while idx < turns.len() && turns[idx].role == TurnRole::Assistant {
                rendered_turns.push(format_turn(&turns[idx]));
                idx += 1;
            }
        }

        exchanges.push(TurnExchange {
            user_preview,
            rendered_turns,
        });
    }
    exchanges
}

fn format_turn(turn: &ParsedTurn) -> String {
    if turn.label.is_empty() {
        turn.body.trim().to_string()
    } else {
        format!("{}: {}", turn.label, turn.body.trim())
    }
}

fn pack_exchanges_into_chunks(exchanges: &[TurnExchange]) -> Vec<String> {
    let mut chunks: Vec<String> = Vec::new();
    let mut buffer = String::new();

    for exchange in exchanges {
        let joined = exchange.rendered_turns.join("\n");
        let joined_len = joined.chars().count();

        if joined_len > MAX_CHUNK_CHARS {
            if !buffer.is_empty() {
                chunks.push(std::mem::take(&mut buffer));
            }
            let prefix = exchange
                .user_preview
                .as_deref()
                .map(|p| format!("User (context): {p}\n"))
                .unwrap_or_default();
            let prefix_len = prefix.chars().count();
            let body_budget = TARGET_CHUNK_CHARS.saturating_sub(prefix_len).max(400);
            let slices = split_long_text(&joined, body_budget, OVERLAP_CHARS);
            for (slice_idx, slice) in slices.into_iter().enumerate() {
                if slice_idx == 0 || prefix.is_empty() {
                    chunks.push(slice);
                } else {
                    chunks.push(format!("{prefix}{slice}"));
                }
            }
            continue;
        }

        let buf_len = buffer.chars().count();
        if !buffer.is_empty()
            && (buf_len + joined_len + 1 > TARGET_CHUNK_CHARS
                || (buf_len >= MIN_MERGE_CHARS && joined_len >= MIN_MERGE_CHARS))
        {
            chunks.push(std::mem::take(&mut buffer));
        }

        if !buffer.is_empty() {
            buffer.push('\n');
        }
        buffer.push_str(&joined);
    }

    if !buffer.is_empty() {
        chunks.push(buffer);
    }

    chunks
}

fn split_long_text(text: &str, max_chars: usize, overlap_chars: usize) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let char_offsets: Vec<usize> = trimmed.char_indices().map(|(b, _)| b).collect();
    let total_chars = char_offsets.len();
    if total_chars <= max_chars {
        return vec![trimmed.to_string()];
    }

    let safe_max = max_chars.max(200);
    let safe_overlap = overlap_chars.min(safe_max / 3);
    let mut chunks = Vec::new();
    let mut start_char = 0usize;

    while start_char < total_chars {
        let end_limit = (start_char + safe_max).min(total_chars);
        let mut chosen_end = end_limit;

        if end_limit < total_chars {
            let start_byte = char_offsets[start_char];
            let end_byte = char_offsets[end_limit];
            let window = &trimmed[start_byte..end_byte];
            if let Some(rel_break) = find_natural_break(window) {
                let break_byte = start_byte + rel_break;
                if let Ok(pos) = char_offsets.binary_search(&break_byte) {
                    if pos > start_char + safe_max / 2 {
                        chosen_end = pos;
                    }
                }
            }
        }

        let slice_start = char_offsets[start_char];
        let slice_end = if chosen_end < total_chars {
            char_offsets[chosen_end]
        } else {
            trimmed.len()
        };
        let piece = trimmed[slice_start..slice_end].trim();
        if !piece.is_empty() {
            chunks.push(piece.to_string());
        }

        if chosen_end >= total_chars {
            break;
        }
        let next_start = chosen_end.saturating_sub(safe_overlap);
        start_char = if next_start <= start_char {
            chosen_end
        } else {
            next_start
        };
    }

    chunks
}

fn find_natural_break(window: &str) -> Option<usize> {
    let min_pos = window.len() / 2;
    if let Some(idx) = window.rfind("\n\n") {
        if idx >= min_pos {
            return Some(idx + 2);
        }
    }
    if let Some(idx) = window.rfind('\n') {
        if idx >= min_pos {
            return Some(idx + 1);
        }
    }
    for delim in [". ", "? ", "! "] {
        if let Some(idx) = window.rfind(delim) {
            if idx >= min_pos {
                return Some(idx + delim.len());
            }
        }
    }
    if let Some(idx) = window.rfind(' ') {
        if idx >= min_pos {
            return Some(idx + 1);
        }
    }
    None
}

fn truncate_on_word(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    let count = trimmed.chars().count();
    if count <= max_chars {
        return trimmed.to_string();
    }
    let byte_end = trimmed
        .char_indices()
        .nth(max_chars)
        .map(|(b, _)| b)
        .unwrap_or(trimmed.len());
    let head = &trimmed[..byte_end];
    match head.rfind(' ') {
        Some(pos) if pos > byte_end / 2 => format!("{}...", head[..pos].trim_end()),
        _ => format!("{}...", head.trim_end()),
    }
}

#[cfg(test)]
mod tests {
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
}
