mod dialogue;
mod split;

#[cfg(test)]
mod tests;

use crate::core::domain::parse_iso8601;

use dialogue::{compact_assistant_turn, group_turns_into_exchanges, pack_exchanges_into_chunks};
pub use dialogue::{
    format_turn, parse_dialogue_turns, split_leading_iso_header, strip_leading_iso_header,
    ParsedTurn, TurnRole,
};
use split::{sample_even_slices, split_long_text, truncate_on_word};

pub(super) const TARGET_CHUNK_CHARS: usize = 1_100;
pub(super) const MAX_CHUNK_CHARS: usize = 1_350;
pub(super) const MIN_MERGE_CHARS: usize = 420;
pub(super) const OVERLAP_CHARS: usize = 160;
pub(super) const USER_CONTEXT_PREVIEW_CHARS: usize = 220;
const MAX_CHUNKS_PER_EVENT: usize = 24;

const EMBED_USER_CHUNK_CHARS: usize = 1_000;
const EMBED_EXCHANGE_CHUNK_CHARS: usize = 900;
pub(super) const EMBED_ASSISTANT_HEAD_CHARS: usize = 280;
pub(super) const EMBED_ASSISTANT_TAIL_CHARS: usize = 140;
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
