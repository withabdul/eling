mod adapters;
mod tasks;

use std::collections::BTreeMap;

use crate::core::domain::{
    ActorRole, ItemStatus, ItemType, MemoryEvent, MemoryItem, ScopeUri, VerificationStatus,
};
use crate::core::error::Result;

use super::{DecisionAnswer, DecisionClient, DecisionRequest, DecisionResponse};

struct StaticDecisionClient {
    provider: &'static str,
    answers: BTreeMap<String, DecisionAnswer>,
    fallback_used: bool,
}

impl DecisionClient for StaticDecisionClient {
    fn provider_name(&self) -> &str {
        self.provider
    }

    fn evaluate(&self, _request: &DecisionRequest) -> Result<DecisionResponse> {
        Ok(DecisionResponse {
            provider: self.provider.to_string(),
            answers: self.answers.clone(),
            fallback_used: self.fallback_used,
        })
    }
}

fn sample_event(content: &str, verification_status: VerificationStatus) -> MemoryEvent {
    MemoryEvent {
        id: "evt_test".to_string(),
        seq_no: 1,
        session_id: "sess_1".to_string(),
        scope_uri: ScopeUri::default_personal("eling"),
        author_id: "abdul".to_string(),
        actor_role: ActorRole::User,
        content_raw: content.to_string(),
        occurred_at: "2026-12-07T08:00:00Z".to_string(),
        ingested_at: "2026-12-07T08:00:00Z".to_string(),
        sha256: "abc".to_string(),
        verification_status,
        consolidated_at: None,
        token_estimate: 10,
    }
}

fn sample_item(content: &str) -> MemoryItem {
    MemoryItem {
        id: "itm_existing".to_string(),
        item_type: ItemType::SemanticFact,
        scope_uri: ScopeUri::default_personal("eling"),
        author_id: "abdul".to_string(),
        content: content.to_string(),
        source_event_ids: vec!["evt_1".to_string()],
        valid_from: "2026-12-01T08:00:00Z".to_string(),
        valid_to: None,
        status: ItemStatus::Active,
        supersedes_id: None,
        confidence: 0.9,
        reinforcement_count: 0,
        last_accessed_at: None,
        created_at: "2026-12-01T08:00:00Z".to_string(),
        verification_status: VerificationStatus::Unverified,
    }
}
