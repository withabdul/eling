use eling::core::domain::{
    ActorRole, CandidateKind, ItemType, MemoryEvent, MemoryItem, NewEvent, NewMemoryItem, ScopeUri,
    VerificationStatus,
};
use eling::core::error::Result;
use eling::http::embedder::NoopEmbedder;
use eling::http::llm::{ExtractedCandidate, LlmConsolidationClient};
use eling::sleep::{ConsolidatorConfig, HeuristicConsolidator, SleepConsolidator};
use eling::store::MemoryStore;

#[test]
fn sleep_opt_in_semantic_dedup_and_llm_folding() -> Result<()> {
    struct FoldingMockLlm;
    impl LlmConsolidationClient for FoldingMockLlm {
        fn extract_items(&self, events: &[MemoryEvent]) -> Result<Vec<ExtractedCandidate>> {
            HeuristicConsolidator.extract_items(events)
        }

        fn summarize_cluster(&self, day_key: &str, items: &[MemoryItem]) -> Result<Option<String>> {
            Ok(Some(format!(
                "Synthesized {} gateway milestones for {day_key}",
                items.len()
            )))
        }
    }

    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");
    let e1 = store.append_event(NewEvent {
        session_id: "s-opt".to_string(),
        scope_uri: scope.clone(),
        author_id: "abdul".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Completed gateway schema review on 2026-12-07".to_string(),
        occurred_at: Some("2026-12-07T09:00:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;
    let e2 = store.append_event(NewEvent {
        session_id: "s-opt".to_string(),
        scope_uri: scope.clone(),
        author_id: "abdul".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Finished gateway schema rollout notes on 2026-12-07".to_string(),
        occurred_at: Some("2026-12-07T10:00:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;
    store.mark_events_consolidated(&[e1.id.clone(), e2.id.clone()], "2026-12-07T10:05:00Z")?;

    let n1 = store.insert_item(NewMemoryItem {
        item_type: ItemType::EpisodicNote,
        scope_uri: scope.clone(),
        author_id: "abdul".to_string(),
        content: "Gateway schema review completed on 2026-12-07".to_string(),
        source_event_ids: vec![e1.id.clone()],
        valid_from: Some("2026-12-07T09:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.8,
        verification_status: VerificationStatus::Unverified,
    })?;
    let n2 = store.insert_item(NewMemoryItem {
        item_type: ItemType::EpisodicNote,
        scope_uri: scope.clone(),
        author_id: "abdul".to_string(),
        content: "Gateway schema rollout verified on 2026-12-07".to_string(),
        source_event_ids: vec![e2.id.clone()],
        valid_from: Some("2026-12-07T10:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.85,
        verification_status: VerificationStatus::Unverified,
    })?;

    let f1 = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        author_id: "abdul".to_string(),
        content: "Primary runtime is Bun for local tooling".to_string(),
        source_event_ids: vec![e1.id],
        valid_from: Some("2026-12-07T09:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.80,
        verification_status: VerificationStatus::Unverified,
    })?;
    let f2 = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        author_id: "abdul".to_string(),
        content: "Use Bun runtime for local JS scripts".to_string(),
        source_event_ids: vec![e2.id],
        valid_from: Some("2026-12-07T10:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.90,
        verification_status: VerificationStatus::UserConfirmed,
    })?;

    store.upsert_vector(
        &n1.id,
        CandidateKind::CuratedItem,
        &scope,
        "mock",
        &[1.0, 0.0],
    )?;
    store.upsert_vector(
        &n2.id,
        CandidateKind::CuratedItem,
        &scope,
        "mock",
        &[0.99, 0.14],
    )?;
    store.upsert_vector(
        &f1.id,
        CandidateKind::CuratedItem,
        &scope,
        "mock",
        &[0.0, 1.0],
    )?;
    store.upsert_vector(
        &f2.id,
        CandidateKind::CuratedItem,
        &scope,
        "mock",
        &[0.02, 0.999],
    )?;

    let mut config = ConsolidatorConfig::new(scope.clone(), None);
    config.semantic_dedup = true;
    config.llm_fold = true;
    let consolidator = SleepConsolidator::new(&store, &FoldingMockLlm, &NoopEmbedder, config);
    let report = consolidator.run_once(6163, |_| false)?;

    assert_eq!(report.items_folded, 2);
    assert_eq!(report.items_deduped, 1);

    let active_notes = store.list_active_items_by_type(&scope, ItemType::EpisodicNote, 10)?;
    assert_eq!(active_notes.len(), 1);
    assert!(active_notes[0]
        .content
        .contains("Synthesized 2 gateway milestones for 2026-12-07"));

    let active_facts = store.list_active_items_by_type(&scope, ItemType::SemanticFact, 10)?;
    assert_eq!(active_facts.len(), 1);
    assert_eq!(active_facts[0].id, f2.id);
    assert_eq!(active_facts[0].source_event_ids.len(), 2);
    Ok(())
}
