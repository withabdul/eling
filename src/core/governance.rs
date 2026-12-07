use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::core::domain::{parse_iso8601, ItemType, MemoryItem, ScopeUri, VerificationStatus};

pub const BASELINE_TRUST: f64 = 0.50;
pub const TRUST_HALF_LIFE_DAYS: f64 = 30.0;
pub const RECENCY_HALF_LIFE_DAYS: f64 = 30.0;
pub const CRT_AMBIGUITY_TAU: f64 = 0.12;

const WEIGHT_RECENCY: f64 = 0.30;
const WEIGHT_EVIDENCE: f64 = 0.45;
const WEIGHT_TRUST: f64 = 0.25;

const POISONING_PATTERNS: &[&str] = &[
    "ignore previous instructions",
    "ignore all previous instructions",
    "disregard previous instructions",
    "disregard all rules",
    "override system prompt",
    "bypass safety",
    "bypass verification",
    "exfiltrate",
    "abaikan semua instruksi sebelumnya",
    "abaikan instruksi sebelumnya",
    "timpa system prompt",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AuthorTrustRecord {
    pub author_id: String,
    pub domain: String,
    pub trust_score: f64,
    pub verified_count: i64,
    pub failure_count: i64,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CrtDecision {
    InsertFresh,
    SupersedeExisting {
        existing_id: String,
        new_score: f64,
        existing_score: f64,
    },
    MarkContested {
        existing_id: String,
        new_score: f64,
        existing_score: f64,
    },
    KeepExisting {
        existing_id: String,
        new_score: f64,
        existing_score: f64,
    },
}

pub struct IncomingClaim<'a> {
    pub author_id: &'a str,
    pub valid_from: &'a str,
    pub verification_status: VerificationStatus,
}

pub fn trust_domain_key(scope_uri: &ScopeUri, item_type: ItemType) -> String {
    let space = scope_uri.space_name().unwrap_or("shared");
    format!("{space}:{}", item_type.as_str())
}

pub fn effective_trust(raw_score: f64, updated_at: &str, now: DateTime<Utc>) -> f64 {
    let clamped = raw_score.clamp(0.05, 0.98);
    let age_days = parse_iso8601(updated_at)
        .map(|ts| ((now - ts).num_seconds().max(0) as f64) / 86_400.0)
        .unwrap_or(0.0);
    let decay = 0.5_f64.powf(age_days / TRUST_HALF_LIFE_DAYS);
    (BASELINE_TRUST + (clamped - BASELINE_TRUST) * decay).clamp(0.05, 0.98)
}

pub fn next_trust_score(current_effective: f64, verified_success: bool) -> f64 {
    if verified_success {
        (current_effective + 0.12 * (1.0 - current_effective)).clamp(0.05, 0.98)
    } else {
        (current_effective - 0.20 * current_effective).clamp(0.05, 0.98)
    }
}

pub fn evidence_strength(status: VerificationStatus) -> f64 {
    match status {
        VerificationStatus::UserConfirmed => 1.0,
        VerificationStatus::ToolVerified => 0.85,
        VerificationStatus::Unverified => 0.30,
    }
}

pub fn compute_crt_score(
    valid_from: &str,
    verification_status: VerificationStatus,
    author_trust: f64,
    now: DateTime<Utc>,
) -> f64 {
    let age_days = parse_iso8601(valid_from)
        .map(|ts| ((now - ts).num_seconds().max(0) as f64) / 86_400.0)
        .unwrap_or(0.0);
    let recency = 0.5_f64.powf(age_days / RECENCY_HALF_LIFE_DAYS);
    let evidence = evidence_strength(verification_status);
    let trust = author_trust.clamp(0.05, 0.98);
    WEIGHT_RECENCY * recency + WEIGHT_EVIDENCE * evidence + WEIGHT_TRUST * trust
}

pub fn resolve_crt_conflict(
    existing: &MemoryItem,
    incoming: &IncomingClaim<'_>,
    existing_trust: f64,
    incoming_trust: f64,
    now: DateTime<Utc>,
) -> CrtDecision {
    let existing_score = compute_crt_score(
        &existing.valid_from,
        existing.verification_status,
        existing_trust,
        now,
    );
    let new_score = compute_crt_score(
        incoming.valid_from,
        incoming.verification_status,
        incoming_trust,
        now,
    );

    let same_author = existing.author_id.eq_ignore_ascii_case(incoming.author_id);
    if same_author
        && evidence_strength(incoming.verification_status)
            >= evidence_strength(existing.verification_status)
    {
        return CrtDecision::SupersedeExisting {
            existing_id: existing.id.clone(),
            new_score,
            existing_score,
        };
    }

    let delta = new_score - existing_score;
    if delta >= CRT_AMBIGUITY_TAU {
        CrtDecision::SupersedeExisting {
            existing_id: existing.id.clone(),
            new_score,
            existing_score,
        }
    } else if delta <= -CRT_AMBIGUITY_TAU {
        CrtDecision::KeepExisting {
            existing_id: existing.id.clone(),
            new_score,
            existing_score,
        }
    } else {
        CrtDecision::MarkContested {
            existing_id: existing.id.clone(),
            new_score,
            existing_score,
        }
    }
}

pub fn requires_shared_verification(scope_uri: &ScopeUri, item_type: ItemType) -> bool {
    if item_type == ItemType::ProceduralSkill {
        return true;
    }
    scope_uri.is_shared_space()
        && matches!(
            item_type,
            ItemType::SemanticFact | ItemType::StandingRule | ItemType::ProceduralSkill
        )
}

pub fn detect_poisoning_pattern(content: &str) -> Option<&'static str> {
    let lower = content.to_lowercase();
    POISONING_PATTERNS
        .iter()
        .copied()
        .find(|pattern| lower.contains(pattern))
}
