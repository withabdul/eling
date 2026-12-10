use serde::{Deserialize, Serialize};

use super::enums::{ActorRole, ItemStatus, ItemType, RelationKind, VerificationStatus};
use super::scope::ScopeUri;

fn default_item_author_id() -> String {
    "me".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryEvent {
    pub id: String,
    pub seq_no: i64,
    pub session_id: String,
    pub scope_uri: ScopeUri,
    pub author_id: String,
    #[serde(default)]
    pub actor_role: ActorRole,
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
    pub actor_role: ActorRole,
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
    #[serde(default = "default_item_author_id")]
    pub author_id: String,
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
    pub author_id: String,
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
