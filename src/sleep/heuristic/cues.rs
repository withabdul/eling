use crate::core::domain::{ItemType, MemoryEvent};

pub fn classify_text_heuristically(lower: &str, is_verified: bool) -> ItemType {
    if is_verified && is_explicit_procedural_cue(lower) {
        return ItemType::ProceduralSkill;
    }
    if is_standing_rule_cue(lower) {
        return ItemType::StandingRule;
    }
    if is_preference_cue(lower) {
        return ItemType::Preference;
    }
    if is_semantic_fact_cue(lower) {
        return ItemType::SemanticFact;
    }
    ItemType::EpisodicNote
}

pub(super) fn classify_event_heuristically(event: &MemoryEvent, lower: &str) -> ItemType {
    classify_text_heuristically(lower, event.verification_status.is_verified())
}

pub(super) fn has_durable_classification_cue(lower: &str) -> bool {
    is_standing_rule_cue(lower)
        || is_preference_cue(lower)
        || is_semantic_fact_cue(lower)
        || (!lower.trim_end().ends_with('?') && is_explicit_procedural_cue(lower))
}

fn is_standing_rule_cue(lower: &str) -> bool {
    lower.contains("always ")
        || lower.contains("never ")
        || lower.contains("must ")
        || lower.contains("selalu ")
        || lower.contains("jangan pernah ")
        || lower.contains("wajib ")
}

fn is_preference_cue(lower: &str) -> bool {
    lower.contains("prefer ") || lower.contains("lebih suka ") || lower.contains("my favorite ")
}

fn is_semantic_fact_cue(lower: &str) -> bool {
    lower.contains("switched to ")
        || lower.contains("migrated to ")
        || lower.contains("migrated ")
        || lower.contains("decided to ")
        || lower.contains("replaced ")
        || lower.contains("moved to ")
        || lower.contains("pindah ke ")
        || lower.contains("ganti ke ")
        || lower.contains("sekarang pakai ")
}

fn is_explicit_procedural_cue(lower: &str) -> bool {
    lower.contains("how to ")
        || lower.contains("workaround:")
        || lower.contains("runbook:")
        || lower.contains("recipe:")
        || lower.contains("workflow:")
        || lower.contains("fix:")
        || lower.contains("langkah:")
        || lower.contains("cara ")
}
