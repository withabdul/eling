use eling::core::domain::{
    ActorRole, ItemType, NewEvent, NewMemoryItem, RecallQuery, RelationKind, ScopeUri,
    VerificationStatus,
};
use eling::core::error::Result;
use eling::http::embedder::NoopEmbedder;
use eling::retrieval::HybridRetriever;
use eling::store::MemoryStore;

#[test]
fn eval_50_longmemeval_style_suite() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eval-lme-50");

    let mut total_cases = 0usize;
    let mut passed_cases = 0usize;

    let literal_cases = [
        (
            "ERR_WAL_BUSY_901",
            "Hit ERR_WAL_BUSY_901 during concurrent checkpoint",
        ),
        (
            "src/http/embedder.rs",
            "Updated timeout logic in src/http/embedder.rs",
        ),
        (
            "0xDEADBEEF",
            "Panic dumped marker 0xDEADBEEF on worker thread",
        ),
        (
            "ECONNREFUSED:11434",
            "Ollama returned ECONNREFUSED:11434 when offline",
        ),
        (
            "SIGUSR2_FLUSH",
            "Daemon listens to SIGUSR2_FLUSH for WAL sync",
        ),
        (
            "--features local-onnx",
            "CI checks cargo build --features local-onnx",
        ),
        (
            "ELING_EMBED_DIMS=256",
            "Set ELING_EMBED_DIMS=256 for fast Matryoshka",
        ),
        (
            "sqlite_fts5_unicode61",
            "Tokenizer profile sqlite_fts5_unicode61 active",
        ),
        ("TLS_CERT_PIN_V3", "Rotated gateway pin to TLS_CERT_PIN_V3"),
        (
            "HOOK_EXIT_CODE_0",
            "Fail-open contract enforces HOOK_EXIT_CODE_0",
        ),
    ];
    for (idx, (_, raw)) in literal_cases.iter().enumerate() {
        store.append_event(NewEvent {
            session_id: format!("lit-{idx}"),
            scope_uri: scope.clone(),
            author_id: "user".to_string(),
            actor_role: ActorRole::User,
            content_raw: (*raw).to_string(),
            occurred_at: Some(format!("2026-02-{:02}T09:00:00Z", idx + 1)),
            verification_status: VerificationStatus::ToolVerified,
            idempotency_key: None,
        })?;
    }

    for idx in 0..10 {
        let hub = format!("HubService{idx}");
        let leaf = format!("LeafNode{idx}");
        let secret = format!("policy-token-hop-{idx}");
        let i1 = store.insert_item(NewMemoryItem {
            item_type: ItemType::SemanticFact,
            scope_uri: scope.clone(),
            author_id: "me".to_string(),
            content: format!("{hub} delegates work to {leaf}"),
            source_event_ids: vec![],
            valid_from: Some(format!("2026-03-{:02}T08:00:00Z", idx + 1)),
            valid_to: None,
            supersedes_id: None,
            confidence: 0.9,
            verification_status: VerificationStatus::UserConfirmed,
        })?;
        let i2 = store.insert_item(NewMemoryItem {
            item_type: ItemType::SemanticFact,
            scope_uri: scope.clone(),
            author_id: "me".to_string(),
            content: format!("{leaf} requires {secret}"),
            source_event_ids: vec![],
            valid_from: Some(format!("2026-03-{:02}T09:00:00Z", idx + 1)),
            valid_to: None,
            supersedes_id: None,
            confidence: 0.9,
            verification_status: VerificationStatus::UserConfirmed,
        })?;
        let e_hub = store.upsert_entity(&hub, "entity", &scope)?;
        let e_leaf = store.upsert_entity(&leaf, "entity", &scope)?;
        store.add_link(&i1.id, &e_hub.id, RelationKind::Mentions, &scope)?;
        store.add_link(&i1.id, &e_leaf.id, RelationKind::Mentions, &scope)?;
        store.add_link(&i2.id, &e_leaf.id, RelationKind::Mentions, &scope)?;
    }

    for idx in 0..10 {
        let key = format!("TemporalMetric{idx}");
        let old_val = format!("value-v1-{idx}");
        let new_val = format!("value-v2-{idx}");
        let old_item = store.insert_item(NewMemoryItem {
            item_type: ItemType::SemanticFact,
            scope_uri: scope.clone(),
            author_id: "me".to_string(),
            content: format!("{key} was set to {old_val}"),
            source_event_ids: vec![],
            valid_from: Some("2026-04-01T00:00:00Z".to_string()),
            valid_to: None,
            supersedes_id: None,
            confidence: 0.9,
            verification_status: VerificationStatus::UserConfirmed,
        })?;
        store.insert_item(NewMemoryItem {
            item_type: ItemType::SemanticFact,
            scope_uri: scope.clone(),
            author_id: "me".to_string(),
            content: format!("{key} was set to {new_val}"),
            source_event_ids: vec![],
            valid_from: Some("2026-09-01T00:00:00Z".to_string()),
            valid_to: None,
            supersedes_id: Some(old_item.id),
            confidence: 0.95,
            verification_status: VerificationStatus::UserConfirmed,
        })?;
    }

    let retriever = HybridRetriever::new(&store, &NoopEmbedder);

    for (needle, _) in &literal_cases {
        total_cases += 1;
        let res = retriever.recall(&RecallQuery::new(*needle, scope.clone()))?;
        let grep_hits = store.grep_literal(needle, &scope, false, 5)?;
        if res.raw_evidence.iter().any(|r| r.content.contains(needle))
            || grep_hits.iter().any(|e| e.content_raw.contains(needle))
        {
            passed_cases += 1;
        }
    }

    for idx in 0..10 {
        total_cases += 1;
        let hub = format!("HubService{idx}");
        let expected = format!("policy-token-hop-{idx}");
        let res = retriever.recall(&RecallQuery::new(hub, scope.clone()))?;
        if res
            .distilled_notes
            .iter()
            .any(|n| n.content.contains(&expected))
        {
            passed_cases += 1;
        }
    }

    for idx in 0..10 {
        total_cases += 1;
        let mut q = RecallQuery::new(format!("TemporalMetric{idx}"), scope.clone());
        q.as_of = Some("2026-06-01T00:00:00Z".to_string());
        let res = retriever.recall(&q)?;
        let expected_old = format!("value-v1-{idx}");
        let unexpected_new = format!("value-v2-{idx}");
        if res
            .distilled_notes
            .iter()
            .any(|n| n.content.contains(&expected_old))
            && !res
                .distilled_notes
                .iter()
                .any(|n| n.content.contains(&unexpected_new))
        {
            passed_cases += 1;
        }
    }

    for idx in 0..10 {
        total_cases += 1;
        let res = retriever.recall(&RecallQuery::new(
            format!("TemporalMetric{idx}"),
            scope.clone(),
        ))?;
        let expected_new = format!("value-v2-{idx}");
        let unexpected_old = format!("value-v1-{idx}");
        if res
            .distilled_notes
            .iter()
            .any(|n| n.content.contains(&expected_new))
            && !res
                .distilled_notes
                .iter()
                .any(|n| n.content.contains(&unexpected_old))
        {
            passed_cases += 1;
        }
    }

    for idx in 0..10 {
        total_cases += 1;
        let res = retriever.recall(&RecallQuery::new(
            format!("UnrecordedQuantumArtifact{idx}"),
            scope.clone(),
        ))?;
        if res.raw_evidence.is_empty() && res.distilled_notes.is_empty() {
            passed_cases += 1;
        }
    }

    assert_eq!(total_cases, 50);
    assert!(
        passed_cases >= 45,
        "expected >= 90% pass rate on 50-case LongMemEval suite, got {passed_cases}/{total_cases}"
    );
    assert_eq!(passed_cases, 50);
    Ok(())
}
