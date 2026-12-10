use crate::core::domain::parse_iso8601;

use super::split::{split_long_text, truncate_on_word};
use super::{
    EMBED_ASSISTANT_HEAD_CHARS, EMBED_ASSISTANT_TAIL_CHARS, MAX_CHUNK_CHARS, MIN_MERGE_CHARS,
    OVERLAP_CHARS, TARGET_CHUNK_CHARS, USER_CONTEXT_PREVIEW_CHARS,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnRole {
    User,
    Assistant,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTurn {
    pub role: TurnRole,
    pub label: String,
    pub body: String,
}

pub(super) struct TurnExchange {
    user_preview: Option<String>,
    rendered_turns: Vec<String>,
}

pub fn split_leading_iso_header(text: &str) -> (Option<&str>, &str) {
    if let Some((first_line, rest)) = text.split_once('\n') {
        let trimmed = first_line.trim();
        if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let candidate = inner.trim();
            let is_iso = parse_iso8601(candidate).is_some()
                || chrono::NaiveDate::parse_from_str(candidate, "%Y-%m-%d").is_ok();
            if is_iso {
                return (Some(trimmed), rest.trim());
            }
        }
    }
    (None, text)
}

pub fn strip_leading_iso_header(text: &str) -> &str {
    split_leading_iso_header(text).1
}

pub fn parse_dialogue_turns(text: &str) -> Vec<ParsedTurn> {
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

pub(super) fn group_turns_into_exchanges(turns: &[ParsedTurn]) -> Vec<TurnExchange> {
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

pub fn format_turn(turn: &ParsedTurn) -> String {
    if turn.label.is_empty() {
        turn.body.trim().to_string()
    } else {
        format!("{}: {}", turn.label, turn.body.trim())
    }
}

pub(super) fn pack_exchanges_into_chunks(exchanges: &[TurnExchange]) -> Vec<String> {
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

pub(super) fn compact_assistant_turn(body: &str) -> String {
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
