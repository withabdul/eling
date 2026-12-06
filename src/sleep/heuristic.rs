use chrono::Duration;
use std::collections::HashSet;

use crate::core::domain::{parse_iso8601, ItemType, MemoryEvent, VerificationStatus};
use crate::core::error::Result;
use crate::http::llm::{ExtractedCandidate, LlmConsolidationClient};

pub struct HeuristicConsolidator;

impl LlmConsolidationClient for HeuristicConsolidator {
    fn extract_items(&self, events: &[MemoryEvent]) -> Result<Vec<ExtractedCandidate>> {
        let mut items = Vec::new();
        for event in events {
            if event.author_id == "tool_error" || !passes_admission_gate(&event.content_raw) {
                continue;
            }
            let anchored = anchor_relative_dates(&event.content_raw, &event.occurred_at);
            let lower = anchored.to_lowercase();
            let item_type = classify_event_heuristically(event, &lower);
            let supersedes_hint = if matches!(
                item_type,
                ItemType::StandingRule | ItemType::Preference | ItemType::SemanticFact
            ) {
                Some(anchored.clone())
            } else {
                None
            };
            let entities = extract_simple_entities(&anchored);
            items.push(ExtractedCandidate {
                item_type,
                content: anchored,
                source_event_ids: vec![event.id.clone()],
                valid_from: Some(event.occurred_at.clone()),
                supersedes_hint,
                confidence: if event.verification_status.is_verified() {
                    0.95
                } else {
                    0.75
                },
                entities,
            });
        }
        Ok(items)
    }
}

pub fn passes_admission_gate(content: &str) -> bool {
    let trimmed = content.trim();
    if trimmed.len() < 12 {
        return false;
    }
    let lower = trimmed.to_lowercase();
    const TRIVIAL: &[&str] = &[
        "ok",
        "okay",
        "thanks",
        "thank you",
        "got it",
        "sounds good",
        "sure",
        "makasih",
        "terima kasih",
        "siap",
        "oke",
        "mantap",
        "lanjut",
    ];
    if TRIVIAL.contains(&lower.as_str()) {
        return false;
    }
    trimmed.split_whitespace().count() >= 3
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

fn classify_event_heuristically(event: &MemoryEvent, lower: &str) -> ItemType {
    if event.verification_status == VerificationStatus::ToolVerified {
        return ItemType::ProceduralSkill;
    }
    if lower.contains("always ")
        || lower.contains("never ")
        || lower.contains("must ")
        || lower.contains("selalu ")
        || lower.contains("jangan pernah ")
        || lower.contains("wajib ")
    {
        return ItemType::StandingRule;
    }
    if lower.contains("prefer ") || lower.contains("lebih suka ") || lower.contains("my favorite ")
    {
        return ItemType::Preference;
    }
    if lower.contains("switched to ")
        || lower.contains("migrated to ")
        || lower.contains("decided to ")
        || lower.contains("replaced ")
        || lower.contains("moved to ")
        || lower.contains("pindah ke ")
        || lower.contains("ganti ke ")
        || lower.contains("sekarang pakai ")
    {
        return ItemType::SemanticFact;
    }
    ItemType::EpisodicNote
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
