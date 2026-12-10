use eling::core::domain::{
    ActorRole, CandidateKind, ItemType, NewEvent, NewMemoryItem, RecallQuery, RelationKind,
    ScopeUri, VerificationStatus,
};
use eling::core::error::Result;
use eling::http::embedder::{Embedder, NoopEmbedder};
use eling::retrieval::{render_context_blocks, HybridRetriever};
use eling::store::MemoryStore;

use crate::FAKE_EMBEDDER;

#[test]
fn hybrid_rrf_fuses_fts_and_dense_vectors_with_scope_isolation() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope_alpha = ScopeUri::parse("user:me/proj:alpha")?;
    let scope_beta = ScopeUri::parse("user:me/proj:beta")?;

    let evt_alpha = store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope_alpha.clone(),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Use OAuth with JWT tokens for mobile sessions".to_string(),
        occurred_at: Some("2026-12-05T09:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;
    store.upsert_vector(
        &evt_alpha.id,
        CandidateKind::RawEvent,
        &scope_alpha,
        FAKE_EMBEDDER.model_name(),
        &FAKE_EMBEDDER.encode(&evt_alpha.content_raw),
    )?;

    let evt_beta = store.append_event(NewEvent {
        session_id: "s2".to_string(),
        scope_uri: scope_beta.clone(),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Beta auth secret uses OAuth hardware keys".to_string(),
        occurred_at: Some("2026-12-05T09:05:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;
    store.upsert_vector(
        &evt_beta.id,
        CandidateKind::RawEvent,
        &scope_beta,
        FAKE_EMBEDDER.model_name(),
        &FAKE_EMBEDDER.encode(&evt_beta.content_raw),
    )?;

    let retriever = HybridRetriever::new(&store, &FAKE_EMBEDDER);
    let result = retriever.recall(&RecallQuery::new("auth", scope_alpha))?;

    assert_eq!(result.raw_evidence.len(), 1);
    assert_eq!(result.raw_evidence[0].id, evt_alpha.id);
    assert!(result
        .raw_evidence
        .iter()
        .all(|c| !c.content.contains("Beta auth secret")));
    Ok(())
}

#[test]
fn delta_injection_deduplicates_across_conversation_turns() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");

    store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Rust clippy runs in GitHub CI with warnings denied".to_string(),
        occurred_at: Some("2026-12-05T10:00:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;
    store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "EmbeddingGemma 2 supports 768d Matryoshka vectors".to_string(),
        occurred_at: Some("2026-12-05T11:00:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;

    let retriever = HybridRetriever::new(&store, &NoopEmbedder);

    let mut q1 = RecallQuery::new("clippy GitHub", scope.clone());
    q1.conversation_id = Some("conv-42".to_string());
    let turn1 = retriever.recall_and_record_delta(&q1)?;
    assert_eq!(turn1.raw_evidence.len(), 1);

    let turn2 = retriever.recall_and_record_delta(&q1)?;
    assert!(turn2.raw_evidence.is_empty());
    assert!(turn2.distilled_notes.is_empty());

    let mut q3 = RecallQuery::new("EmbeddingGemma Matryoshka", scope);
    q3.conversation_id = Some("conv-42".to_string());
    let turn3 = retriever.recall_and_record_delta(&q3)?;
    assert_eq!(turn3.raw_evidence.len(), 1);
    assert!(turn3.raw_evidence[0].content.contains("EmbeddingGemma"));
    Ok(())
}

#[test]
fn retrieval_fuses_entity_graph_sqe_near_dedupe_and_recent_turns() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling-ret");

    let item_a = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        author_id: "me".to_string(),
        content: "AuroraGateway forwards traffic to BillingCore".to_string(),
        source_event_ids: vec![],
        valid_from: Some("2026-12-01T08:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.9,
        verification_status: VerificationStatus::UserConfirmed,
    })?;
    let item_b = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        author_id: "me".to_string(),
        content: "BillingCore enforces strict idempotency headers".to_string(),
        source_event_ids: vec![],
        valid_from: Some("2026-12-02T08:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.9,
        verification_status: VerificationStatus::UserConfirmed,
    })?;
    let ent_aurora = store.upsert_entity("AuroraGateway", "entity", &scope)?;
    let ent_billing = store.upsert_entity("BillingCore", "entity", &scope)?;
    store.add_link(&item_a.id, &ent_aurora.id, RelationKind::Mentions, &scope)?;
    store.add_link(&item_a.id, &ent_billing.id, RelationKind::Mentions, &scope)?;
    store.add_link(&item_b.id, &ent_billing.id, RelationKind::Mentions, &scope)?;

    store.append_event(NewEvent {
        session_id: "s2".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Primary database uses SQLite WAL persistence".to_string(),
        occurred_at: Some("2026-12-06T08:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;
    store.append_event(NewEvent {
        session_id: "s2".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Latest status check completed cleanly".to_string(),
        occurred_at: Some("2026-12-06T12:00:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;

    let retriever = HybridRetriever::new(&store, &NoopEmbedder);

    let graph_recall = retriever.recall(&RecallQuery::new("AuroraGateway", scope.clone()))?;
    assert!(graph_recall
        .distilled_notes
        .iter()
        .any(|n| n.content.contains("strict idempotency headers")));

    let mut sqe_query = RecallQuery::new("db", scope);
    sqe_query.recent_turns_limit = 2;
    let sqe_recall = retriever.recall(&sqe_query)?;
    assert!(sqe_recall
        .raw_evidence
        .iter()
        .any(|r| r.content.contains("SQLite WAL")));
    let rendered = render_context_blocks(&sqe_recall, true);
    assert!(rendered.contains("[RECENT RAW TURNS]"));
    assert!(rendered.contains("Latest status check completed cleanly"));
    Ok(())
}
