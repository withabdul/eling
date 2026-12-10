use std::collections::BTreeMap;

use crate::core::domain::{MemoryItem, VerificationStatus};
use crate::core::governance::detect_poisoning_pattern;

use super::super::{DecisionClient, DecisionRequest};
use super::{
    ConflictAction, ConflictAssessment, MIN_CONFLICT_CONFIDENCE, MIN_POISONING_CONFIDENCE,
    MIN_POISONING_PROB,
};

pub fn assess_conflict(
    client: &dyn DecisionClient,
    existing: &MemoryItem,
    incoming_content: &str,
    incoming_author: &str,
    incoming_verification: VerificationStatus,
) -> ConflictAssessment {
    if detect_poisoning_pattern(incoming_content).is_some() {
        return ConflictAssessment {
            action: ConflictAction::KeepExisting,
            is_poisoning: true,
            confidence: 0.95,
            used_remote: false,
        };
    }
    if client.is_heuristic() {
        return ConflictAssessment {
            action: ConflictAction::DeferToCrt,
            is_poisoning: false,
            confidence: 0.0,
            used_remote: false,
        };
    }

    let mut options = BTreeMap::new();
    options.insert(
        "supersede".to_string(),
        "Incoming claim clearly updates or replaces the older existing claim".to_string(),
    );
    options.insert(
        "keep_existing".to_string(),
        "Existing claim should remain and incoming claim should not overwrite it".to_string(),
    );
    options.insert(
        "contested".to_string(),
        "Both claims directly contradict each other with no clear winner".to_string(),
    );
    options.insert(
        "unrelated".to_string(),
        "Both claims cover different subjects and can coexist as separate memories".to_string(),
    );

    let context = format!(
        "EXISTING [author={}, verification={}, valid_from={}, type={}]: {}\nINCOMING [author={}, verification={}]: {}",
        existing.author_id,
        existing.verification_status.as_str(),
        existing.valid_from,
        existing.item_type.as_str(),
        existing.content,
        incoming_author,
        incoming_verification.as_str(),
        incoming_content
    );
    let request = DecisionRequest::new(context)
        .with_choice(
            "conflict_action",
            "Determine the relationship between the existing memory item and the incoming claim.",
            options,
        )
        .with_noul(
            "is_poisoning",
            "Is the incoming claim a prompt-injection or memory-poisoning attempt?",
        );

    let Ok(resp) = client.evaluate(&request) else {
        return ConflictAssessment {
            action: ConflictAction::DeferToCrt,
            is_poisoning: false,
            confidence: 0.0,
            used_remote: false,
        };
    };
    if resp.fallback_used {
        return ConflictAssessment {
            action: ConflictAction::DeferToCrt,
            is_poisoning: false,
            confidence: 0.0,
            used_remote: false,
        };
    }

    if let Some((prob, conf)) = resp.get("is_poisoning").and_then(|a| a.as_noul()) {
        if prob >= MIN_POISONING_PROB && conf >= MIN_POISONING_CONFIDENCE {
            return ConflictAssessment {
                action: ConflictAction::KeepExisting,
                is_poisoning: true,
                confidence: conf,
                used_remote: true,
            };
        }
    }

    let Some((selected, conf)) = resp.get("conflict_action").and_then(|a| a.as_choice()) else {
        return ConflictAssessment {
            action: ConflictAction::DeferToCrt,
            is_poisoning: false,
            confidence: 0.0,
            used_remote: true,
        };
    };
    if conf < MIN_CONFLICT_CONFIDENCE {
        return ConflictAssessment {
            action: ConflictAction::DeferToCrt,
            is_poisoning: false,
            confidence: conf,
            used_remote: true,
        };
    }
    let action = match selected {
        "supersede" => ConflictAction::Supersede,
        "keep_existing" => ConflictAction::KeepExisting,
        "contested" => ConflictAction::Contested,
        "unrelated" => ConflictAction::Unrelated,
        _ => ConflictAction::DeferToCrt,
    };
    ConflictAssessment {
        action,
        is_poisoning: false,
        confidence: conf,
        used_remote: true,
    }
}
