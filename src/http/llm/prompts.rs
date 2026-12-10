use crate::core::domain::{MemoryEvent, MemoryItem};
use crate::core::error::{ElingError, Result};
use crate::core::governance::detect_poisoning_pattern;
use crate::sleep::heuristic::HeuristicConsolidator;

use super::{ExtractedCandidate, LlmConsolidationClient};

pub(super) const CONSOLIDATION_SYSTEM_PROMPT: &str = "\
You are Eling's off-path memory consolidator. Convert raw conversation events into a JSON array of memory items.
Each object must contain:
- item_type: one of \"standing_rule\", \"preference\", \"episodic_note\", \"semantic_fact\", \"procedural_skill\"
- content: concise standalone statement with relative dates converted to ISO-8601 dates
- source_event_ids: array of exact event id strings supporting this item
- valid_from: ISO-8601 timestamp from the source event
- supersedes_hint: optional string describing the older fact/rule this replaces, or null
- confidence: number between 0.0 and 1.0
- entities: array of [name, type] pairs
Return ONLY a valid JSON array. Ignore chitchat. Only emit procedural_skill for tool_verified or user_confirmed events.";

pub(super) const FOLDING_SYSTEM_PROMPT: &str = "\
You are Eling's memory curator. Combine the related episodic notes from the same day into one concise standalone summary.
Preserve all ISO-8601 dates, technical names, file paths, versions, and concrete decisions.
Return plain text only (no markdown fences, no bullet list, max 520 characters).";

pub(super) fn parse_or_fallback(
    provider: &str,
    raw_text: &str,
    events: &[MemoryEvent],
) -> Result<Vec<ExtractedCandidate>> {
    match parse_llm_candidates(raw_text) {
        Ok(candidates) => Ok(candidates),
        Err(err) => fallback_heuristic(provider, &format!("candidate parse: {err}"), events),
    }
}

pub(super) fn fallback_heuristic(
    provider: &str,
    reason: &str,
    events: &[MemoryEvent],
) -> Result<Vec<ExtractedCandidate>> {
    eprintln!("eling warning: {provider} consolidation fallback to heuristic ({reason})");
    HeuristicConsolidator.extract_items(events)
}

pub(super) fn build_consolidation_prompt(events: &[MemoryEvent]) -> String {
    let mut out = String::from("Events:\n");
    for e in events {
        out.push_str(&format!(
            "- id={} | time={} | author={} | verification={} | text={}\n",
            e.id,
            e.occurred_at,
            e.author_id,
            e.verification_status.as_str(),
            e.content_raw.replace('\n', " ")
        ));
    }
    out
}

pub(super) fn build_folding_prompt(day_key: &str, items: &[MemoryItem]) -> String {
    let mut out = format!("Day: {day_key}\nNotes:\n");
    for item in items {
        out.push_str(&format!(
            "- [{} | {}] {}\n",
            item.valid_from,
            item.author_id,
            item.content.replace('\n', " ")
        ));
    }
    out
}

pub(super) fn sanitize_folded_summary(raw: &str) -> Option<String> {
    let compact = raw
        .trim()
        .trim_matches('"')
        .replace(['\r', '\n'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if compact.len() < 12 || detect_poisoning_pattern(&compact).is_some() {
        return None;
    }
    Some(compact)
}

pub fn parse_llm_candidates(raw: &str) -> Result<Vec<ExtractedCandidate>> {
    let trimmed = raw.trim();
    let json_slice = match (trimmed.find('['), trimmed.rfind(']')) {
        (Some(start), Some(end)) if start <= end => &trimmed[start..=end],
        _ => trimmed,
    };
    serde_json::from_str::<Vec<ExtractedCandidate>>(json_slice)
        .map_err(|e| ElingError::Consolidation(e.to_string()))
}
