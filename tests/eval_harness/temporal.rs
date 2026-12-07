use eling::core::domain::{
    ActorRole, ItemType, NewEvent, NewMemoryItem, RecallQuery, ScopeUri, VerificationStatus,
};
use eling::core::error::Result;
use eling::http::embedder::NoopEmbedder;
use eling::retrieval::{render_context_blocks, HybridRetriever};
use eling::store::MemoryStore;

#[test]
fn eval_longmemeval_temporal_update_and_chronological_order() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eval-temporal");

    let e1 = store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Primary production database is SQLite".to_string(),
        occurred_at: Some("2026-01-10T10:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;
    let f1 = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        author_id: "me".to_string(),
        content: "Primary production database is SQLite".to_string(),
        source_event_ids: vec![e1.id.clone()],
        valid_from: Some("2026-01-10T10:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.9,
        verification_status: VerificationStatus::UserConfirmed,
    })?;

    let e2 = store.append_event(NewEvent {
        session_id: "s2".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Migrated primary production database to PostgreSQL".to_string(),
        occurred_at: Some("2026-06-15T10:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;
    let f2 = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        author_id: "me".to_string(),
        content: "Primary production database is PostgreSQL".to_string(),
        source_event_ids: vec![e2.id.clone()],
        valid_from: Some("2026-06-15T10:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: Some(f1.id),
        confidence: 0.95,
        verification_status: VerificationStatus::UserConfirmed,
    })?;

    let e3 = store.append_event(NewEvent {
        session_id: "s3".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Upgraded primary production database to CockroachDB".to_string(),
        occurred_at: Some("2026-11-20T10:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;
    let _f3 = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        author_id: "me".to_string(),
        content: "Primary production database is CockroachDB".to_string(),
        source_event_ids: vec![e3.id],
        valid_from: Some("2026-11-20T10:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: Some(f2.id),
        confidence: 1.0,
        verification_status: VerificationStatus::UserConfirmed,
    })?;

    let retriever = HybridRetriever::new(&store, &NoopEmbedder);

    let current = retriever.recall(&RecallQuery::new(
        "primary production database",
        scope.clone(),
    ))?;
    let current_rendered = render_context_blocks(&current, true);
    assert!(current_rendered.contains("CockroachDB"));
    assert!(!current
        .distilled_notes
        .iter()
        .any(|n| n.content.contains("SQLite")));
    assert!(!current
        .distilled_notes
        .iter()
        .any(|n| n.content.contains("PostgreSQL")));

    for pair in current.raw_evidence.windows(2) {
        assert!(pair[0].occurred_at <= pair[1].occurred_at);
    }

    let mut historical_query = RecallQuery::new("primary production database", scope);
    historical_query.as_of = Some("2026-07-01T00:00:00Z".to_string());
    let historical = retriever.recall(&historical_query)?;
    assert!(historical
        .distilled_notes
        .iter()
        .any(|n| n.content.contains("PostgreSQL")));
    assert!(!historical
        .distilled_notes
        .iter()
        .any(|n| n.content.contains("CockroachDB")));
    Ok(())
}

#[test]
fn eval_disagreement_surfacing_and_abstention_guardrail() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::parse("org:acme/proj:core")?;

    let claim_a = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        author_id: "abdul".to_string(),
        content: "Production cluster deploys to Singapore region".to_string(),
        source_event_ids: vec![],
        valid_from: Some("2026-12-05T08:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.85,
        verification_status: VerificationStatus::ToolVerified,
    })?;
    let claim_b = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        author_id: "budi".to_string(),
        content: "Production cluster deploys to Tokyo region".to_string(),
        source_event_ids: vec![],
        valid_from: Some("2026-12-05T08:10:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.85,
        verification_status: VerificationStatus::ToolVerified,
    })?;

    store.mark_contested(&claim_a.id, &claim_b.id, &scope)?;

    let retriever = HybridRetriever::new(&store, &NoopEmbedder);
    let recalled = retriever.recall(&RecallQuery::new("production cluster region", scope))?;
    let rendered = render_context_blocks(&recalled, false);

    assert_eq!(recalled.contested_items.len(), 2);
    assert!(rendered.contains("[CONTESTED CLAIMS — VERIFY PROVENANCE]"));
    assert!(rendered.contains("Singapore"));
    assert!(rendered.contains("Tokyo"));
    assert!(rendered.contains("[VERIFICATION & ABSTENTION GUARDRAIL]"));
    Ok(())
}
