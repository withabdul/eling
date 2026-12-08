use chrono::{Duration, SecondsFormat, Utc};

use eling::core::chunking::chunk_event_content;
use eling::core::domain::{
    ActorRole, CandidateKind, ItemType, NewEvent, NewMemoryItem, RecallQuery, RelationKind,
    ScopeUri, VerificationStatus,
};
use eling::core::error::Result;
use eling::http::embedder::{Embedder, NoopEmbedder};
use eling::retrieval::{render_context_blocks, HybridRetriever};
use eling::sleep::{ConsolidatorConfig, HeuristicConsolidator, SleepConsolidator};
use eling::store::{ChunkVectorEntry, MemoryStore};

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

#[test]
fn chunk_vectors_temporal_boost_multi_session_and_chunk_unlearning() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling-v2-retrieval");

    let filler = "This assistant guide covers general gardening soil drainage tips. ".repeat(30);
    let dentist_session = format!(
        "[2023-05-06T10:00:00Z]\n\
         User: I visited the dentist downtown for a crown checkup.\n\
         Assistant: {filler}\n\
         User: The appointment went smoothly."
    );
    let seattle_session = format!(
        "[2023-05-14T10:00:00Z]\n\
         User: I flew to Seattle for a coffee roastery weekend trip.\n\
         Assistant: {filler}\n\
         User: Pike Place was crowded."
    );
    let old_dentist_session = format!(
        "[2023-01-10T10:00:00Z]\n\
         User: I visited the dentist downtown for a routine cleaning.\n\
         Assistant: {filler}\n\
         User: Glad to hear that went well."
    );

    let e_dentist = store.append_event(NewEvent {
        session_id: "sess-dentist-may".to_string(),
        scope_uri: scope.clone(),
        author_id: "session".to_string(),
        actor_role: ActorRole::User,
        content_raw: dentist_session.clone(),
        occurred_at: Some("2023-05-06T10:00:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;
    let e_seattle = store.append_event(NewEvent {
        session_id: "sess-seattle-may".to_string(),
        scope_uri: scope.clone(),
        author_id: "session".to_string(),
        actor_role: ActorRole::User,
        content_raw: seattle_session,
        occurred_at: Some("2023-05-14T10:00:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;
    let _e_old = store.append_event(NewEvent {
        session_id: "sess-dentist-jan".to_string(),
        scope_uri: scope.clone(),
        author_id: "session".to_string(),
        actor_role: ActorRole::User,
        content_raw: old_dentist_session,
        occurred_at: Some("2023-01-10T10:00:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;

    let dentist_chunks = chunk_event_content(&dentist_session, Some("2023-05-06T10:00:00Z"));
    assert!(dentist_chunks.len() >= 2);
    let vec_one = vec![1.0_f32, 0.0, 0.0];
    let entries: Vec<ChunkVectorEntry<'_>> = dentist_chunks
        .iter()
        .map(|c| ChunkVectorEntry {
            record_id: &e_dentist.id,
            chunk_index: c.chunk_index,
            record_kind: CandidateKind::RawEvent,
            scope_uri: &scope,
            model_name: "test-model",
            vector: &vec_one,
            is_user_chunk: c.is_user_digest,
        })
        .collect();
    store.upsert_chunk_vectors_batch(&entries)?;

    let chunk_vec_hits = store.search_chunk_vectors(&vec_one, &scope, 5, true)?;
    assert_eq!(chunk_vec_hits.len(), 1);
    assert_eq!(chunk_vec_hits[0].0, e_dentist.id);

    let retriever = HybridRetriever::new(&store, &NoopEmbedder);

    let mut temporal_q =
        RecallQuery::new("When did I visit the dentist two weeks ago?", scope.clone());
    temporal_q.as_of = Some("2023-05-20T12:00:00Z".to_string());
    let temporal_res = retriever.recall(&temporal_q)?;
    let top_temporal = temporal_res
        .raw_evidence
        .iter()
        .max_by(|a, b| a.score.total_cmp(&b.score))
        .expect("temporal match returned");
    assert_eq!(top_temporal.id, e_dentist.id);

    let mut multi_q = RecallQuery::new(
        "How many days passed between my visit to the dentist and my trip to Seattle?",
        scope.clone(),
    );
    multi_q.as_of = Some("2023-05-20T12:00:00Z".to_string());
    let multi_res = retriever.recall(&multi_q)?;
    let multi_ids: Vec<&str> = multi_res
        .raw_evidence
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert!(multi_ids.contains(&e_dentist.id.as_str()));
    assert!(multi_ids.contains(&e_seattle.id.as_str()));

    let forget_report = store.forget_matching("crown checkup", &scope)?;
    assert_eq!(forget_report.deleted_events, 1);
    assert!(store
        .search_chunk_vectors(&vec_one, &scope, 5, true)?
        .is_empty());
    Ok(())
}

#[test]
fn real_usage_defaults_reference_time_and_boosts_single_turn_user_events() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling-real-usage");

    let now = Utc::now();
    let yesterday_iso = (now - Duration::days(1)).to_rfc3339_opts(SecondsFormat::Secs, true);
    let old_iso = (now - Duration::days(45)).to_rfc3339_opts(SecondsFormat::Secs, true);

    let recent_user = store.append_event(NewEvent {
        session_id: "s-recent".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Migrasi cache redis pembayaran tahap kedua".to_string(),
        occurred_at: Some(yesterday_iso.clone()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;
    let _old_user = store.append_event(NewEvent {
        session_id: "s-old".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Migrasi cache redis pembayaran tahap pertama".to_string(),
        occurred_at: Some(old_iso),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;

    let retriever = HybridRetriever::new(&store, &NoopEmbedder);
    let temporal_res = retriever.recall(&RecallQuery::new(
        "apa migrasi cache redis yang gw kerjakan kemarin?",
        scope,
    ))?;
    let top_temporal = temporal_res
        .raw_evidence
        .iter()
        .max_by(|a, b| a.score.total_cmp(&b.score))
        .expect("relative temporal match returned without explicit as_of");
    assert_eq!(top_temporal.id, recent_user.id);

    let scope_auth = ScopeUri::default_personal("eling-user-turn-boost");
    let assistant_evt = store.append_event(NewEvent {
        session_id: "s-a".to_string(),
        scope_uri: scope_auth.clone(),
        author_id: "assistant".to_string(),
        actor_role: ActorRole::Assistant,
        content_raw: "OAuth JWT token rotation policy uses short keys".to_string(),
        occurred_at: Some(yesterday_iso.clone()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;
    let user_evt = store.append_event(NewEvent {
        session_id: "s-u".to_string(),
        scope_uri: scope_auth.clone(),
        author_id: "abdul".to_string(),
        actor_role: ActorRole::User,
        content_raw: "OAuth JWT token rotation policy keeps short keys".to_string(),
        occurred_at: Some(yesterday_iso.clone()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;
    store.mark_events_consolidated(
        &[assistant_evt.id.clone(), user_evt.id.clone()],
        &yesterday_iso,
    )?;

    let config = ConsolidatorConfig::new(scope_auth.clone(), None);
    let consolidator =
        SleepConsolidator::new(&store, &HeuristicConsolidator, &FAKE_EMBEDDER, config);
    let _ = consolidator.run_once(7777, |_| false)?;

    let vec_index = store.load_scoped_vectors(&scope_auth, 4)?;
    let query_vec = FAKE_EMBEDDER.encode("auth oauth jwt");
    let chunk_hits = vec_index.search_chunks(&query_vec, 5, true);
    assert_eq!(chunk_hits.len(), 1);
    assert_eq!(chunk_hits[0].0, user_evt.id);

    let dense_retriever = HybridRetriever::new(&store, &FAKE_EMBEDDER);
    let recalled = dense_retriever.recall(&RecallQuery::new(
        "What is my OAuth JWT token rotation policy?",
        scope_auth,
    ))?;
    let top_dense = recalled
        .raw_evidence
        .iter()
        .max_by(|a, b| a.score.total_cmp(&b.score))
        .expect("dense match returned");
    assert_eq!(top_dense.id, user_evt.id);
    assert_ne!(top_dense.id, assistant_evt.id);
    Ok(())
}

#[test]
fn read_merge_combines_team_and_personal_spaces_with_author_filter_and_isolation() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let team_scope = ScopeUri::for_space("acme", "eling");
    let personal_scope = ScopeUri::for_space("personal", "eling");
    let other_scope = ScopeUri::for_space("other-team", "eling");

    store.append_event(NewEvent {
        session_id: "s-team".to_string(),
        scope_uri: team_scope.clone(),
        author_id: "budi".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Acme deployment pipeline runs CanaryCheck before prod".to_string(),
        occurred_at: Some("2026-12-06T09:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;
    store.append_event(NewEvent {
        session_id: "s-personal".to_string(),
        scope_uri: personal_scope.clone(),
        author_id: "abdul".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Personal CanaryCheck debug flag is VERBOSE_CANARY=1".to_string(),
        occurred_at: Some("2026-12-06T10:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;
    store.append_event(NewEvent {
        session_id: "s-other".to_string(),
        scope_uri: other_scope,
        author_id: "charlie".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Other team secret CanaryCheck token must never leak".to_string(),
        occurred_at: Some("2026-12-06T11:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;

    let retriever = HybridRetriever::new(&store, &NoopEmbedder);

    let mut merged_query = RecallQuery::new("CanaryCheck", team_scope.clone());
    merged_query.read_scopes = vec![team_scope.clone(), personal_scope.clone()];
    let merged = retriever.recall(&merged_query)?;
    assert_eq!(merged.raw_evidence.len(), 2);
    let rendered = render_context_blocks(&merged, true);
    assert!(rendered.contains("budi"));
    assert!(rendered.contains("abdul"));
    assert!(rendered.contains("space:acme"));
    assert!(rendered.contains("space:personal"));
    assert!(!rendered.contains("Other team secret"));

    let mut author_query = RecallQuery::new("CanaryCheck", team_scope.clone());
    author_query.read_scopes = vec![team_scope, personal_scope];
    author_query.author_filter = Some("budi".to_string());
    let filtered = retriever.recall(&author_query)?;
    assert_eq!(filtered.raw_evidence.len(), 1);
    assert_eq!(filtered.raw_evidence[0].author_id.as_deref(), Some("budi"));
    Ok(())
}
