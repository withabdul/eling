mod cues;
mod gate;

use chrono::Duration;
use std::collections::HashSet;

use crate::core::domain::{parse_iso8601, ActorRole, ItemType, MemoryEvent};
use crate::core::error::Result;
use crate::http::llm::{ExtractedCandidate, LlmConsolidationClient};

use cues::classify_event_heuristically;
use gate::is_routine_tool_event;

pub use cues::classify_text_heuristically;
pub use gate::{is_routine_tool_receipt, is_salient_episodic_note, passes_admission_gate};

pub struct HeuristicConsolidator;

impl LlmConsolidationClient for HeuristicConsolidator {
    fn extract_items(&self, events: &[MemoryEvent]) -> Result<Vec<ExtractedCandidate>> {
        let mut items = Vec::new();
        for event in events {
            if event.actor_role == ActorRole::ToolError
                || event.author_id == "tool_error"
                || is_routine_tool_event(event)
                || !passes_admission_gate(&event.content_raw)
            {
                continue;
            }
            let anchored = anchor_relative_dates(&event.content_raw, &event.occurred_at);
            let lower = anchored.to_lowercase();
            let item_type = classify_event_heuristically(event, &lower);
            if item_type == ItemType::EpisodicNote
                && !is_salient_episodic_note(&anchored, event.verification_status.is_verified())
            {
                continue;
            }
            let confidence = if event.verification_status.is_verified() {
                0.95
            } else {
                0.75
            };
            items.push(build_candidate(event, item_type, anchored, confidence));
        }
        Ok(items)
    }
}

pub fn anchor_relative_dates(content: &str, occurred_at: &str) -> String {
    let Some(base_dt) = parse_iso8601(occurred_at) else {
        return content.to_string();
    };
    let today = base_dt.format("%Y-%m-%d").to_string();
    let yesterday = (base_dt - Duration::days(1)).format("%Y-%m-%d").to_string();
    let tomorrow = (base_dt + Duration::days(1)).format("%Y-%m-%d").to_string();

    let mut out = content.to_string();
    let lower = out.to_lowercase();
    if (lower.contains("yesterday") || lower.contains("kemarin")) && !out.contains(&yesterday) {
        out.push_str(&format!(" [ref:yesterday={yesterday}]"));
    }
    if (lower.contains("today") || lower.contains("hari ini")) && !out.contains(&today) {
        out.push_str(&format!(" [ref:today={today}]"));
    }
    if (lower.contains("tomorrow") || lower.contains("besok")) && !out.contains(&tomorrow) {
        out.push_str(&format!(" [ref:tomorrow={tomorrow}]"));
    }
    out
}

pub fn build_candidate_from_assessment(
    event: &MemoryEvent,
    item_type: ItemType,
    confidence: f64,
) -> ExtractedCandidate {
    let anchored = anchor_relative_dates(&event.content_raw, &event.occurred_at);
    build_candidate(event, item_type, anchored, confidence.clamp(0.0, 1.0))
}

fn build_candidate(
    event: &MemoryEvent,
    item_type: ItemType,
    anchored: String,
    confidence: f64,
) -> ExtractedCandidate {
    let supersedes_hint = if matches!(
        item_type,
        ItemType::StandingRule | ItemType::Preference | ItemType::SemanticFact
    ) {
        Some(anchored.clone())
    } else {
        None
    };
    let entities = extract_simple_entities(&anchored);
    ExtractedCandidate {
        item_type,
        content: anchored,
        source_event_ids: vec![event.id.clone()],
        valid_from: Some(event.occurred_at.clone()),
        supersedes_hint,
        confidence,
        entities,
    }
}

fn extract_simple_entities(content: &str) -> Vec<(String, String)> {
    let mut entities = Vec::new();
    let mut seen = HashSet::new();
    for raw in content.split_whitespace() {
        let cleaned =
            raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_' && c != '/');
        if cleaned.len() >= 3
            && (cleaned.contains('/') || cleaned.chars().next().is_some_and(char::is_uppercase))
            && seen.insert(cleaned.to_string())
        {
            let kind = if cleaned.contains('/') {
                "path"
            } else {
                "entity"
            };
            entities.push((cleaned.to_string(), kind.to_string()));
        }
    }
    entities.truncate(8);
    entities
}
