use serde::{Deserialize, Serialize};

use super::enums::{CandidateKind, ItemStatus, ItemType, VerificationStatus};
use super::scope::ScopeUri;
use super::types::{MemoryEvent, MemoryItem};

#[derive(Debug, Clone)]
pub struct RecallQuery {
    pub text: String,
    pub scope_uri: ScopeUri,
    pub read_scopes: Vec<ScopeUri>,
    pub author_filter: Option<String>,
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
            read_scopes: Vec::new(),
            author_filter: None,
            as_of: None,
            reference_time: None,
            limit: 10,
            raw_slot_limit: 4,
            recent_turns_limit: 0,
            include_contested: true,
            conversation_id: None,
        }
    }

    pub fn effective_scopes(&self) -> Vec<ScopeUri> {
        if self.read_scopes.is_empty() {
            return vec![self.scope_uri.clone()];
        }
        let mut out = Vec::with_capacity(self.read_scopes.len());
        for scope in &self.read_scopes {
            if !out.contains(scope) {
                out.push(scope.clone());
            }
        }
        if out.is_empty() {
            out.push(self.scope_uri.clone());
        }
        out
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoredCandidate {
    pub id: String,
    pub kind: CandidateKind,
    pub item_type: Option<ItemType>,
    pub status: Option<ItemStatus>,
    pub author_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_uri: Option<ScopeUri>,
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
