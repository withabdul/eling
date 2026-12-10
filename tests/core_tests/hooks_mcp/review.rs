use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::BufReader;
use tempfile::tempdir;

use eling::core::domain::{
    ActorRole, ItemType, NewEvent, NewMemoryItem, ScopeUri, VerificationStatus,
};
use eling::core::error::Result;
use eling::hooks::{
    handle_pre_invocation_with_decision, CommonHookInput, HookContext, PreInvocationInput,
};
use eling::http::decision::{DecisionAnswer, DecisionClient, DecisionRequest, DecisionResponse};
use eling::http::embedder::NoopEmbedder;
use eling::mcp::McpServer;
use eling::store::MemoryStore;

#[test]
fn pre_invocation_decision_filter_removes_irrelevant_candidates() -> Result<()> {
    struct FilteringDecisionClient;
    impl DecisionClient for FilteringDecisionClient {
        fn provider_name(&self) -> &str {
            "mock-filter"
        }

        fn evaluate(&self, request: &DecisionRequest) -> Result<DecisionResponse> {
            let mut answers = BTreeMap::new();
            for key in request.questions.keys() {
                if let Some(idx_str) = key.strip_prefix("rel_") {
                    let marker = format!("[c{idx_str}]");
                    let relevant = request
                        .context
                        .lines()
                        .find(|line| line.starts_with(&marker))
                        .is_some_and(|line| line.contains("WAL"));
                    answers.insert(
                        key.clone(),
                        DecisionAnswer::Noul {
                            probability: if relevant { 0.95 } else { 0.08 },
                            confidence: 0.92,
                        },
                    );
                }
            }
            Ok(DecisionResponse {
                provider: "mock-filter".to_string(),
                answers,
                fallback_used: false,
            })
        }
    }

    let dir = tempdir()?;
    let db_path = dir.path().join("memory.db");
    let store = MemoryStore::open(&db_path)?;
    let scope = ScopeUri::default_personal("eling");
    store.append_event(NewEvent {
        session_id: "s-1".to_string(),
        scope_uri: scope.clone(),
        author_id: "abdul".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Storage engine runs SQLite WAL mode for database reliability".to_string(),
        occurred_at: Some("2026-12-07T08:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;
    store.append_event(NewEvent {
        session_id: "s-2".to_string(),
        scope_uri: scope.clone(),
        author_id: "abdul".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Lunch menu discussion near database office lobby".to_string(),
        occurred_at: Some("2026-12-07T08:05:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;

    let mut ctx = HookContext::new(db_path, None);
    ctx.spawn_sleep = false;
    ctx.decision_filter = true;
    let out = handle_pre_invocation_with_decision(
        &store,
        &NoopEmbedder,
        Some(&FilteringDecisionClient),
        &PreInvocationInput {
            common: CommonHookInput {
                conversation_id: Some("conv-filter-1".to_string()),
                last_user_input: Some("Which database mode is used?".to_string()),
                ..CommonHookInput::default()
            },
            invocation_num: Some(1),
            initial_num_steps: Some(1),
        },
        &ctx,
        Some(&scope),
    )?;
    assert_eq!(out.inject_steps.len(), 1);
    let injected = &out.inject_steps[0].system_message.system_message;
    assert!(injected.contains("SQLite WAL"));
    assert!(!injected.contains("Lunch menu"));
    Ok(())
}

#[test]
fn mcp_memory_review_workflow_lists_inspects_approves_edits_rejects_and_resolves() -> Result<()> {
    let dir = tempdir()?;
    let rules_path = dir.path().join("AGENTS.md");
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");

    let evt = store.append_event(NewEvent {
        session_id: "s-rev".to_string(),
        scope_uri: scope.clone(),
        author_id: "abdul".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Prefer bun runtime for project scripts".to_string(),
        occurred_at: Some("2026-12-07T08:00:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;
    let unverified_item = store.insert_item(NewMemoryItem {
        item_type: ItemType::EpisodicNote,
        scope_uri: scope.clone(),
        author_id: "abdul".to_string(),
        content: "Prefer bun runtime for project scripts".to_string(),
        source_event_ids: vec![evt.id],
        valid_from: Some("2026-12-07T08:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.75,
        verification_status: VerificationStatus::Unverified,
    })?;
    let conflict_a = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        author_id: "abdul".to_string(),
        content: "Primary payment gateway is Xendit".to_string(),
        source_event_ids: Vec::new(),
        valid_from: Some("2026-12-07T08:01:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.85,
        verification_status: VerificationStatus::ToolVerified,
    })?;
    let conflict_b = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        author_id: "budi".to_string(),
        content: "Primary payment gateway is Midtrans".to_string(),
        source_event_ids: Vec::new(),
        valid_from: Some("2026-12-07T08:02:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.85,
        verification_status: VerificationStatus::ToolVerified,
    })?;
    store.mark_contested(&conflict_a.id, &conflict_b.id, &scope)?;

    let server = McpServer::new(&store, &NoopEmbedder, scope.clone(), Some(&rules_path));
    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"memory_review","arguments":{"action":"list"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"memory_review","arguments":{"action":"inspect","item_id":conflict_a.id}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"memory_review","arguments":{"action":"approve","item_id":unverified_item.id,"item_type":"standing_rule"}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"memory_review","arguments":{"action":"edit","item_id":unverified_item.id,"content":"Always prefer bun runtime for project scripts"}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"memory_review","arguments":{"action":"resolve","winner_id":conflict_b.id}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"memory_review","arguments":{"action":"reject","item_id":unverified_item.id,"purge":true}}}),
    ];
    let mut input = String::new();
    for r in reqs {
        input.push_str(&r.to_string());
        input.push('\n');
    }
    let mut out_buf = Vec::new();
    server.serve_stdio(BufReader::new(input.as_bytes()), &mut out_buf)?;
    let responses: Vec<Value> = String::from_utf8_lossy(&out_buf)
        .lines()
        .map(|l| serde_json::from_str(l).expect("valid mcp json"))
        .collect();
    assert_eq!(responses.len(), 6);
    for resp in &responses {
        assert_eq!(resp["result"]["isError"], json!(false));
    }

    let list_items: Vec<Value> = serde_json::from_str(
        responses[0]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )?;
    assert_eq!(list_items.len(), 3);

    let inspected: Value = serde_json::from_str(
        responses[1]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )?;
    assert_eq!(inspected["conflicting_items"].as_array().unwrap().len(), 1);

    assert_eq!(
        store
            .list_contested_items_multi(std::slice::from_ref(&scope), 10)?
            .len(),
        0
    );
    assert_eq!(
        store.get_item(&conflict_b.id)?.unwrap().verification_status,
        VerificationStatus::UserConfirmed
    );
    assert!(store.get_item(&unverified_item.id)?.is_none());
    Ok(())
}
