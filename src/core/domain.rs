use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::fmt::Write as _;
use std::path::Path;

use crate::core::error::{ElingError, Result};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ScopeUri(String);

impl ScopeUri {
    pub fn parse(raw: impl AsRef<str>) -> Result<Self> {
        let trimmed = raw.as_ref().trim();
        if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
            return Err(ElingError::InvalidScope(trimmed.to_string()));
        }
        let segments: Vec<&str> = trimmed.split('/').collect();
        if segments.is_empty() {
            return Err(ElingError::InvalidScope(trimmed.to_string()));
        }
        for segment in segments {
            let Some((key, val)) = segment.split_once(':') else {
                return Err(ElingError::InvalidScope(trimmed.to_string()));
            };
            if key.is_empty() || val.is_empty() {
                return Err(ElingError::InvalidScope(trimmed.to_string()));
            }
        }
        Ok(Self(trimmed.to_string()))
    }

    pub fn default_personal(project_slug: &str) -> Self {
        let sanitized: String = project_slug
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        let slug = sanitized.trim_matches('-');
        let final_slug = if slug.is_empty() { "default" } else { slug };
        Self(format!("user:me/proj:{final_slug}"))
    }

    pub fn from_path_or_default(path: Option<&Path>) -> Self {
        if let Some(name) = path.and_then(Path::file_name).and_then(|n| n.to_str()) {
            return Self::default_personal(name);
        }
        Self::default_personal("default")
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn sql_like_pattern(&self) -> String {
        if let Some(prefix) = self.0.strip_suffix('*') {
            format!("{}%", escape_sql_like(prefix))
        } else {
            format!("{}/%", escape_sql_like(&self.0))
        }
    }

    pub fn matches(&self, target: &ScopeUri) -> bool {
        if let Some(prefix) = self.0.strip_suffix('*') {
            target.0.starts_with(prefix)
        } else {
            self.0 == target.0 || target.0.starts_with(&format!("{}/", self.0))
        }
    }
}

fn escape_sql_like(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

impl fmt::Display for ScopeUri {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationStatus {
    Unverified,
    ToolVerified,
    UserConfirmed,
}

impl VerificationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unverified => "unverified",
            Self::ToolVerified => "tool_verified",
            Self::UserConfirmed => "user_confirmed",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "tool_verified" => Self::ToolVerified,
            "user_confirmed" => Self::UserConfirmed,
            _ => Self::Unverified,
        }
    }

    pub fn is_verified(self) -> bool {
        matches!(self, Self::ToolVerified | Self::UserConfirmed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemType {
    StandingRule,
    Preference,
    EpisodicNote,
    SemanticFact,
    ProceduralSkill,
}

impl ItemType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::StandingRule => "standing_rule",
            Self::Preference => "preference",
            Self::EpisodicNote => "episodic_note",
            Self::SemanticFact => "semantic_fact",
            Self::ProceduralSkill => "procedural_skill",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "standing_rule" => Some(Self::StandingRule),
            "preference" => Some(Self::Preference),
            "episodic_note" => Some(Self::EpisodicNote),
            "semantic_fact" => Some(Self::SemanticFact),
            "procedural_skill" => Some(Self::ProceduralSkill),
            _ => None,
        }
    }

    pub fn is_rule_like(self) -> bool {
        matches!(self, Self::StandingRule | Self::Preference)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    Active,
    Superseded,
    Contested,
    Deleted,
}

impl ItemStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Superseded => "superseded",
            Self::Contested => "contested",
            Self::Deleted => "deleted",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "active" => Some(Self::Active),
            "superseded" => Some(Self::Superseded),
            "contested" => Some(Self::Contested),
            "deleted" => Some(Self::Deleted),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateKind {
    RawEvent,
    CuratedItem,
}

impl CandidateKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RawEvent => "raw_event",
            Self::CuratedItem => "curated_item",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "raw_event" => Some(Self::RawEvent),
            "curated_item" => Some(Self::CuratedItem),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationKind {
    Mentions,
    Supersedes,
    DependsOn,
    Contradicts,
}

impl RelationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mentions => "mentions",
            Self::Supersedes => "supersedes",
            Self::DependsOn => "depends_on",
            Self::Contradicts => "contradicts",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "mentions" => Some(Self::Mentions),
            "supersedes" => Some(Self::Supersedes),
            "depends_on" => Some(Self::DependsOn),
            "contradicts" => Some(Self::Contradicts),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryEvent {
    pub id: String,
    pub seq_no: i64,
    pub session_id: String,
    pub scope_uri: ScopeUri,
    pub author_id: String,
    pub content_raw: String,
    pub occurred_at: String,
    pub ingested_at: String,
    pub sha256: String,
    pub verification_status: VerificationStatus,
    pub consolidated_at: Option<String>,
    pub token_estimate: i64,
}

#[derive(Debug, Clone)]
pub struct NewEvent {
    pub session_id: String,
    pub scope_uri: ScopeUri,
    pub author_id: String,
    pub content_raw: String,
    pub occurred_at: Option<String>,
    pub verification_status: VerificationStatus,
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryItem {
    pub id: String,
    pub item_type: ItemType,
    pub scope_uri: ScopeUri,
    pub content: String,
    pub source_event_ids: Vec<String>,
    pub valid_from: String,
    pub valid_to: Option<String>,
    pub status: ItemStatus,
    pub supersedes_id: Option<String>,
    pub confidence: f64,
    pub reinforcement_count: i64,
    pub last_accessed_at: Option<String>,
    pub created_at: String,
    pub verification_status: VerificationStatus,
}

#[derive(Debug, Clone)]
pub struct NewMemoryItem {
    pub item_type: ItemType,
    pub scope_uri: ScopeUri,
    pub content: String,
    pub source_event_ids: Vec<String>,
    pub valid_from: Option<String>,
    pub valid_to: Option<String>,
    pub supersedes_id: Option<String>,
    pub confidence: f64,
    pub verification_status: VerificationStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entity {
    pub id: String,
    pub name: String,
    pub entity_type: String,
    pub scope_uri: ScopeUri,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryLink {
    pub id: String,
    pub source_id: String,
    pub target_id: String,
    pub relation: RelationKind,
    pub scope_uri: ScopeUri,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct RecallQuery {
    pub text: String,
    pub scope_uri: ScopeUri,
    pub as_of: Option<String>,
    pub reference_time: Option<String>,
    pub limit: usize,
    pub raw_slot_limit: usize,
    pub recent_turns_limit: usize,
    pub include_contested: bool,
    pub conversation_id: Option<String>,
}

impl RecallQuery {
    pub fn new(text: impl Into<String>, scope_uri: ScopeUri) -> Self {
        Self {
            text: text.into(),
            scope_uri,
            as_of: None,
            reference_time: None,
            limit: 10,
            raw_slot_limit: 4,
            recent_turns_limit: 0,
            include_contested: true,
            conversation_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoredCandidate {
    pub id: String,
    pub kind: CandidateKind,
    pub item_type: Option<ItemType>,
    pub status: Option<ItemStatus>,
    pub author_id: Option<String>,
    pub content: String,
    pub occurred_at: String,
    pub score: f64,
    pub verification_status: VerificationStatus,
    pub source_event_ids: Vec<String>,
    pub supersedes_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecallResult {
    pub standing_rules: Vec<MemoryItem>,
    pub raw_evidence: Vec<ScoredCandidate>,
    pub distilled_notes: Vec<ScoredCandidate>,
    pub contested_items: Vec<ScoredCandidate>,
    #[serde(default)]
    pub recent_turns: Vec<MemoryEvent>,
    pub new_injected_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ForgetReport {
    pub deleted_events: usize,
    pub deleted_items: usize,
    pub repaired_items: usize,
    pub deleted_vectors: usize,
    pub deleted_links: usize,
}

pub fn now_iso8601() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub fn parse_iso8601(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

pub fn estimate_tokens(text: &str) -> i64 {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return 0;
    }
    trimmed.len().div_ceil(4) as i64
}

pub fn sha256_hex(content: &str) -> String {
    let digest = Sha256::digest(content.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub fn normalize_vector(raw: &[f32], target_dims: Option<usize>) -> Vec<f32> {
    let slice = match target_dims {
        Some(dims) if dims > 0 && dims < raw.len() => &raw[..dims],
        _ => raw,
    };
    let norm_sq: f32 = slice.iter().map(|v| v * v).sum();
    if norm_sq <= f32::EPSILON {
        return slice.to_vec();
    }
    let inv_norm = norm_sq.sqrt().recip();
    slice.iter().map(|v| v * inv_norm).collect()
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0_f64;
    let mut norm_a = 0.0_f64;
    let mut norm_b = 0.0_f64;
    for (&a_val, &b_val) in a.iter().zip(b.iter()) {
        let av = f64::from(a_val);
        let bv = f64::from(b_val);
        dot += av * bv;
        norm_a += av * av;
        norm_b += bv * bv;
    }
    let denom = (norm_a * norm_b).sqrt();
    if denom <= f64::EPSILON {
        0.0
    } else {
        dot / denom
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_uri_sql_like_pattern_matches_hierarchy_and_escapes_wildcards() {
        let parent = ScopeUri::parse("org:acme/proj:my_core").expect("valid scope");
        assert_eq!(parent.sql_like_pattern(), r"org:acme/proj:my\_core/%");

        let wildcard = ScopeUri::parse("user:me/proj:*").expect("valid wildcard");
        assert_eq!(wildcard.sql_like_pattern(), "user:me/proj:%");

        let child = ScopeUri::parse("org:acme/proj:my_core/agent:1").expect("valid child");
        let sibling = ScopeUri::parse("org:acme/proj:my_core2").expect("valid sibling");
        assert!(parent.matches(&child));
        assert!(!parent.matches(&sibling));
    }

    #[test]
    fn scope_uri_from_path_or_default_uses_leaf_directory() {
        let derived = ScopeUri::from_path_or_default(Some(Path::new("/work/My Project")));
        assert_eq!(derived.as_str(), "user:me/proj:my-project");
        assert_eq!(
            ScopeUri::from_path_or_default(None).as_str(),
            "user:me/proj:default"
        );
    }

    #[test]
    fn cosine_similarity_rejects_mismatched_dimensions() {
        let a = [1.0_f32, 0.0, 0.0];
        let b = [1.0_f32, 0.0];
        assert_eq!(cosine_similarity(&a, &b), 0.0);
        assert!((cosine_similarity(&a, &a) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn normalize_vector_truncates_and_normalizes() {
        let out = normalize_vector(&[3.0, 4.0, 100.0], Some(2));
        assert_eq!(out.len(), 2);
        assert!((out[0] - 0.6).abs() < 1e-6);
        assert!((out[1] - 0.8).abs() < 1e-6);
    }
}
