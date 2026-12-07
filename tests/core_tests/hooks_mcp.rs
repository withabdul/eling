use serde_json::{json, Value};
use std::io::{BufReader, Write};
use tempfile::tempdir;

use eling::core::config::{write_workspace_config, WorkspaceConfig};
use eling::core::domain::{
    ActorRole, ItemType, NewEvent, NewMemoryItem, RecallQuery, ScopeUri, VerificationStatus,
};
use eling::core::error::Result;
use eling::hooks::{
    dispatch_hook, handle_post_tool_use, handle_pre_invocation, handle_stop,
    sanitize_transcript_content, CommonHookInput, HookContext, HookDispatch, HookEventKind,
    HookHarness, PostToolUseInput, PreInvocationInput, StopHookInput, ToolCallPayload,
};
use eling::http::embedder::NoopEmbedder;
use eling::mcp::McpServer;
use eling::retrieval::HybridRetriever;
use eling::store::MemoryStore;

#[test]
fn hooks_handle_pre_invocation_stop_transcript_cursor_and_post_tool_use() -> Result<()> {
    let dir = tempdir()?;
    let db_path = dir.path().join("memory.db");
    let rules_path = dir.path().join("AGENTS.md");
    let transcript_path = dir.path().join("transcript.jsonl");

    let store = MemoryStore::open(&db_path)?;
    let mut ctx = HookContext::new(db_path, Some(rules_path));
    ctx.spawn_sleep = false;

    {
        let mut f = std::fs::File::create(&transcript_path)?;
        writeln!(
            f,
            r#"{{"role":"user","content":"We chose SQLite FTS5 for sub-millisecond BM25 recall","timestamp":"2026-12-06T09:00:00Z"}}"#
        )?;
        writeln!(
            f,
            r#"{{"role":"assistant","content":"Configured SQLite FTS5 with unicode61 tokenizer","timestamp":"2026-12-06T09:00:05Z"}}"#
        )?;
    }

    let common = CommonHookInput {
        conversation_id: Some("conv-hook-1".to_string()),
        workspace_paths: Some(vec!["D:/withabdul/projects/eling".to_string()]),
        transcript_path: Some(transcript_path.to_string_lossy().to_string()),
        last_user_input: Some("Which index handles BM25 recall?".to_string()),
        ..CommonHookInput::default()
    };

    let stop_out = handle_stop(
        &store,
        &StopHookInput {
            common: common.clone(),
            termination_reason: Some("NO_TOOL_CALL".to_string()),
            ..StopHookInput::default()
        },
        &ctx,
        None,
    )?;
    assert_eq!(stop_out.decision, "stop");

    let scope = ScopeUri::default_personal("eling");
    assert_eq!(store.timeline(&scope, None, None, 10)?.len(), 2);

    {
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&transcript_path)?;
        writeln!(
            f,
            r#"{{"role":"user","content":"Also use Matryoshka 256d vectors","timestamp":"2026-12-06T09:01:00Z"}}"#
        )?;
    }

    let _ = handle_stop(
        &store,
        &StopHookInput {
            common: common.clone(),
            termination_reason: Some("NO_TOOL_CALL".to_string()),
            ..StopHookInput::default()
        },
        &ctx,
        None,
    )?;
    assert_eq!(store.timeline(&scope, None, None, 10)?.len(), 3);

    let pre_out = handle_pre_invocation(
        &store,
        &NoopEmbedder,
        &PreInvocationInput {
            common: common.clone(),
            invocation_num: Some(1),
            initial_num_steps: Some(1),
        },
        &ctx,
        None,
    )?;
    assert_eq!(pre_out.inject_steps.len(), 1);
    assert!(pre_out.inject_steps[0]
        .system_message
        .system_message
        .contains("SQLite FTS5"));

    let _ = handle_post_tool_use(
        &store,
        &PostToolUseInput {
            common,
            tool_call: Some(ToolCallPayload {
                id: Some("toolu_99".to_string()),
                name: Some("run_command".to_string()),
                args: Some(json!({"CommandLine": "cargo test --all-targets"})),
            }),
            step_idx: Some(4),
            error: Some(String::new()),
        },
        None,
    )?;

    let events = store.timeline(&scope, None, None, 10)?;
    assert!(events
        .iter()
        .any(|e| e.verification_status == VerificationStatus::ToolVerified));
    Ok(())
}

#[test]
fn mcp_stdio_protocol_serves_initialize_list_and_eight_tools() -> Result<()> {
    let dir = tempdir()?;
    let rules_path = dir.path().join("AGENTS.md");
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");
    store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Project eling stores SQLite WAL database in PLUGIN_DATA".to_string(),
        occurred_at: Some("2026-12-06T10:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;

    let server = McpServer::new(&store, &NoopEmbedder, scope, Some(rules_path.as_path()));
    let requests = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"memory_ingest","arguments":{"text":"Multi-harness clients write verbatim events through MCP","verified":true}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"memory_remember","arguments":{"content":"Use bun instead of npm","item_type":"standing_rule"}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"memory_sleep","arguments":{"batch_limit":50}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"memory_search","arguments":{"query":"PLUGIN_DATA"}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"memory_timeline","arguments":{"limit":5}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"memory_grep","arguments":{"pattern":"SQLite*PLUGIN_DATA"}}}),
        json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"memory_forget","arguments":{"query":"PLUGIN_DATA"}}}),
    ];
    let mut input_str = String::new();
    for req in requests {
        input_str.push_str(&req.to_string());
        input_str.push('\n');
    }

    let mut output_buf: Vec<u8> = Vec::new();
    server.serve_stdio(BufReader::new(input_str.as_bytes()), &mut output_buf)?;

    let output_text = String::from_utf8_lossy(&output_buf);
    let responses: Vec<Value> = output_text
        .lines()
        .map(|l| serde_json::from_str(l).expect("valid json response"))
        .collect();

    assert_eq!(responses.len(), 9);
    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "eling");
    assert_eq!(
        responses[1]["result"]["tools"].as_array().map(Vec::len),
        Some(8)
    );
    assert_eq!(responses[2]["result"]["isError"], false);
    assert!(responses[2]["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .contains("Multi-harness clients"));
    assert!(responses[3]["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .contains("Stored standing_rule"));
    assert!(std::fs::read_to_string(&rules_path)?.contains("Use bun instead of npm"));
    assert!(responses[4]["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .contains("\"acquired_lease\":true"));
    assert!(responses[5]["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .contains("PLUGIN_DATA"));
    assert!(responses[6]["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .contains("MEMORY TIMELINE"));
    assert!(responses[7]["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .contains("MEMORY GREP MATCHES"));
    assert!(responses[8]["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .contains("deleted_events=1"));
    Ok(())
}

#[test]
fn multi_harness_hook_adapters_support_codex_and_cursor() -> Result<()> {
    let dir = tempdir()?;
    let db_path = dir.path().join("memory.db");
    let rules_path = dir.path().join("AGENTS.md");
    let store = MemoryStore::open(&db_path)?;
    let scope = ScopeUri::default_personal("eling");
    store.append_event(NewEvent {
        session_id: "s-codex".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Database uses SQLite WAL with FTS5".to_string(),
        occurred_at: Some("2026-12-07T08:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;

    let mut ctx = HookContext::new(db_path, Some(rules_path.clone()));
    ctx.spawn_sleep = false;
    let dispatch = HookDispatch {
        store: &store,
        embedder: &NoopEmbedder,
        ctx: &ctx,
        scope_override: None,
    };

    let codex_prompt = json!({
        "session_id": "codex-1",
        "cwd": "D:/withabdul/projects/eling",
        "prompt": "What database does this project use?"
    })
    .to_string();
    let codex_out = dispatch_hook(
        HookHarness::Codex,
        HookEventKind::PreInvocation,
        &codex_prompt,
        &dispatch,
    )?;
    assert_eq!(
        codex_out["hookSpecificOutput"]["hookEventName"],
        "UserPromptSubmit"
    );
    assert!(codex_out["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or("")
        .contains("SQLite WAL"));

    let codex_tool_ok = json!({
        "session_id": "codex-1",
        "cwd": "D:/withabdul/projects/eling",
        "tool_name": "Bash",
        "tool_use_id": "call-bash-1",
        "tool_input": { "command": "cargo clippy --all-targets" },
        "tool_response": { "exit_code": 0 }
    })
    .to_string();
    let _ = dispatch_hook(
        HookHarness::Codex,
        HookEventKind::PostToolUse,
        &codex_tool_ok,
        &dispatch,
    )?;

    let cursor_prompt = json!({
        "conversation_id": "cursor-1",
        "workspace_roots": ["D:/withabdul/projects/eling"],
        "prompt": "Remember: prefer bun over npm"
    })
    .to_string();
    let cursor_out = dispatch_hook(
        HookHarness::Cursor,
        HookEventKind::PreInvocation,
        &cursor_prompt,
        &dispatch,
    )?;
    assert_eq!(cursor_out["continue"], true);
    assert!(std::fs::read_to_string(&rules_path)?.contains("prefer bun over npm"));

    let cursor_shell_err = json!({
        "conversation_id": "cursor-1",
        "workspace_roots": ["D:/withabdul/projects/eling"],
        "command": "cargo test",
        "exit_code": 101,
        "output": "test failed"
    })
    .to_string();
    let _ = dispatch_hook(
        HookHarness::Cursor,
        HookEventKind::PostToolUse,
        &cursor_shell_err,
        &dispatch,
    )?;

    let events = store.timeline(&scope, None, None, 20)?;
    assert!(events.iter().any(|e| e
        .content_raw
        .contains("Verified command succeeded: cargo clippy")));
    assert!(events
        .iter()
        .any(|e| e.author_id == "tool_error" && e.content_raw.contains("exit 101")));
    Ok(())
}

#[test]
fn hooks_sanitize_xml_wrappers_and_skip_re_injection_mid_turn() -> Result<()> {
    let raw = "<USER_REQUEST>\nUse llama-server Vulkan on Intel Core 5\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: 2026-12-06T16:35:11+07:00.\n</ADDITIONAL_METADATA>";
    assert_eq!(
        sanitize_transcript_content(raw),
        "Use llama-server Vulkan on Intel Core 5"
    );
    assert_eq!(
        sanitize_transcript_content("[RETRIEVED EVIDENCE — CHRONOLOGICAL]\n- item"),
        ""
    );

    let dir = tempdir()?;
    let db_path = dir.path().join("memory.db");
    let store = MemoryStore::open(&db_path)?;
    let mut ctx = HookContext::new(db_path, None);
    ctx.spawn_sleep = false;

    let scope = ScopeUri::default_personal("eling");
    let evt = store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Use llama-server Vulkan for EmbeddingGemma 2".to_string(),
        occurred_at: Some("2026-12-06T09:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;

    let common = CommonHookInput {
        conversation_id: Some("conv-dedupe".to_string()),
        workspace_paths: Some(vec!["D:/withabdul/projects/eling".to_string()]),
        last_user_input: Some("llama-server Vulkan".to_string()),
        ..CommonHookInput::default()
    };

    let inv1 = handle_pre_invocation(
        &store,
        &NoopEmbedder,
        &PreInvocationInput {
            common: common.clone(),
            invocation_num: Some(1),
            initial_num_steps: Some(1),
        },
        &ctx,
        None,
    )?;
    assert_eq!(inv1.inject_steps.len(), 1);

    let inv2 = handle_pre_invocation(
        &store,
        &NoopEmbedder,
        &PreInvocationInput {
            common,
            invocation_num: Some(2),
            initial_num_steps: Some(3),
        },
        &ctx,
        None,
    )?;
    assert!(inv2.inject_steps.is_empty());

    let _item = store.insert_item(NewMemoryItem {
        item_type: ItemType::EpisodicNote,
        scope_uri: scope.clone(),
        author_id: "me".to_string(),
        content: "Use llama-server Vulkan for EmbeddingGemma 2".to_string(),
        source_event_ids: vec![evt.id],
        valid_from: Some("2026-12-06T09:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.9,
        verification_status: VerificationStatus::UserConfirmed,
    })?;

    let retriever = HybridRetriever::new(&store, &NoopEmbedder);
    let mut query = RecallQuery::new("llama-server Vulkan", scope);
    query.conversation_id = Some("conv-dedupe".to_string());
    let after_sleep = retriever.recall(&query)?;
    assert!(after_sleep.raw_evidence.is_empty());
    assert!(after_sleep.distilled_notes.is_empty());
    Ok(())
}

#[test]
fn hooks_and_mcp_support_workspace_team_space_author_and_read_merge() -> Result<()> {
    let dir = tempdir()?;
    let repo_dir = dir.path().join("team-repo");
    std::fs::create_dir_all(&repo_dir)?;
    write_workspace_config(
        &repo_dir,
        &WorkspaceConfig {
            space: Some("acme".to_string()),
            project: Some("portal".to_string()),
            read_spaces: vec![],
            author: Some("abdul".to_string()),
        },
    )?;

    let db_path = dir.path().join("memory.db");
    let store = MemoryStore::open(&db_path)?;
    let personal_scope = ScopeUri::for_space("personal", "portal");
    let team_scope = ScopeUri::for_space("acme", "portal");

    store.append_event(NewEvent {
        session_id: "s-personal".to_string(),
        scope_uri: personal_scope.clone(),
        author_id: "abdul".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Personal shortcut uses bun test for Portal quick checks".to_string(),
        occurred_at: Some("2026-12-07T08:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;

    let mut ctx = HookContext::new(db_path, None);
    ctx.spawn_sleep = false;
    let common = CommonHookInput {
        conversation_id: Some("conv-team-1".to_string()),
        workspace_paths: Some(vec![repo_dir.to_string_lossy().to_string()]),
        last_user_input: Some("Portal deployment checklist uses bun test".to_string()),
        ..CommonHookInput::default()
    };

    let _ = handle_stop(
        &store,
        &StopHookInput {
            common: common.clone(),
            termination_reason: Some("NO_TOOL_CALL".to_string()),
            ..StopHookInput::default()
        },
        &ctx,
        None,
    )?;

    let team_events = store.timeline(&team_scope, None, None, 10)?;
    assert_eq!(team_events.len(), 1);
    assert_eq!(team_events[0].author_id, "abdul");
    assert_eq!(team_events[0].actor_role, ActorRole::User);

    let pre = handle_pre_invocation(
        &store,
        &NoopEmbedder,
        &PreInvocationInput {
            common,
            invocation_num: Some(1),
            initial_num_steps: Some(1),
        },
        &ctx,
        None,
    )?;
    assert_eq!(pre.inject_steps.len(), 1);
    let injected = &pre.inject_steps[0].system_message.system_message;
    assert!(injected.contains("Personal shortcut"));
    assert!(injected.contains("Portal deployment checklist"));

    let server = McpServer::new(&store, &NoopEmbedder, team_scope.clone(), None)
        .with_author("budi")
        .with_read_scopes(vec![team_scope, personal_scope]);
    let reqs = [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"memory_ingest","arguments":{"text":"Budi configured Portal staging gateway"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"memory_search","arguments":{"query":"Portal","author_id":"budi"}}}),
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
    let search_text = responses[1]["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("");
    assert!(search_text.contains("Budi configured Portal staging gateway"));
    assert!(!search_text.contains("Personal shortcut"));
    Ok(())
}

#[test]
fn pre_invocation_decision_filter_removes_irrelevant_candidates() -> Result<()> {
    use eling::hooks::handle_pre_invocation_with_decision;
    use eling::http::decision::{
        DecisionAnswer, DecisionClient, DecisionRequest, DecisionResponse,
    };
    use std::collections::BTreeMap;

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

#[test]
fn cli_remember_stores_curated_item_and_mcp_emits_deprecation_warning() -> Result<()> {
    let dir = tempdir()?;
    let db_path = dir.path().join("memory.db");
    let rules_path = dir.path().join("AGENTS.md");
    let bin = env!("CARGO_BIN_EXE_eling");

    let remember_json_out = std::process::Command::new(bin)
        .args([
            "--db",
            db_path.to_str().unwrap(),
            "--rules-md",
            rules_path.to_str().unwrap(),
            "--scope",
            "space:personal/proj:cli-test",
            "--author",
            "abdul",
            "remember",
            "--item-type",
            "standing_rule",
            "--json",
            "Always use bun runtime",
        ])
        .output()?;
    assert!(
        remember_json_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&remember_json_out.stderr)
    );
    let parsed: Value = serde_json::from_slice(&remember_json_out.stdout)?;
    assert_eq!(parsed["item"]["item_type"], json!("standing_rule"));
    assert_eq!(
        parsed["item"]["verification_status"],
        json!("user_confirmed")
    );
    assert_eq!(parsed["item"]["content"], json!("Always use bun runtime"));
    assert_eq!(parsed["kept_existing"], json!(false));

    let rules_md = std::fs::read_to_string(&rules_path)?;
    assert!(rules_md.contains("Always use bun runtime"));

    let remember_text_out = std::process::Command::new(bin)
        .args([
            "--db",
            db_path.to_str().unwrap(),
            "--rules-md",
            rules_path.to_str().unwrap(),
            "--scope",
            "space:personal/proj:cli-test",
            "remember",
            "--item-type",
            "semantic_fact",
            "Primary database is SQLite",
        ])
        .output()?;
    assert!(remember_text_out.status.success());
    let stdout_text = String::from_utf8_lossy(&remember_text_out.stdout);
    assert!(stdout_text.contains("Stored semantic_fact"));
    assert!(stdout_text.contains("Primary database is SQLite"));

    let mcp_out = std::process::Command::new(bin)
        .args([
            "--db",
            db_path.to_str().unwrap(),
            "--rules-md",
            rules_path.to_str().unwrap(),
            "mcp",
        ])
        .stdin(std::process::Stdio::null())
        .output()?;
    assert!(mcp_out.status.success());
    assert!(mcp_out.stdout.is_empty());
    let mcp_stderr = String::from_utf8_lossy(&mcp_out.stderr);
    assert!(mcp_stderr.contains("deprecated"));
    Ok(())
}

#[test]
fn cli_global_flags_stdin_all_projects_and_status_work() -> Result<()> {
    let dir = tempdir()?;
    let db_path = dir.path().join("memory.db");
    let rules_path = dir.path().join("AGENTS.md");
    let bin = env!("CARGO_BIN_EXE_eling");

    let mut remember_stdin = std::process::Command::new(bin)
        .args([
            "remember",
            "--db",
            db_path.to_str().unwrap(),
            "--rules-md",
            rules_path.to_str().unwrap(),
            "--scope",
            "space:personal/proj:alpha",
            "--author",
            "abdul",
            "--item-type",
            "standing_rule",
            "--stdin",
            "--json",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    remember_stdin
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"Use $BUN_HOME and single quotes safely\n")?;
    let remember_out = remember_stdin.wait_with_output()?;
    assert!(
        remember_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&remember_out.stderr)
    );
    let remember_json: Value = serde_json::from_slice(&remember_out.stdout)?;
    assert_eq!(
        remember_json["item"]["content"],
        json!("Use $BUN_HOME and single quotes safely")
    );

    let mut ingest_dash = std::process::Command::new(bin)
        .args([
            "ingest",
            "--db",
            db_path.to_str().unwrap(),
            "--scope",
            "space:personal/proj:beta",
            "--verified",
            "-",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    ingest_dash
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"Cross-project sentinel token: E_ALPHA_BETA_42")?;
    let ingest_out = ingest_dash.wait_with_output()?;
    assert!(
        ingest_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&ingest_out.stderr)
    );

    let grep_all = std::process::Command::new(bin)
        .args([
            "grep",
            "--db",
            db_path.to_str().unwrap(),
            "--scope",
            "space:personal/proj:alpha",
            "--all-projects",
            "--json",
            "E_ALPHA_BETA_42",
        ])
        .output()?;
    assert!(grep_all.status.success());
    let grep_events: Vec<Value> = serde_json::from_slice(&grep_all.stdout)?;
    assert_eq!(grep_events.len(), 1);
    assert_eq!(
        grep_events[0]["scope_uri"],
        json!("space:personal/proj:beta")
    );

    let status_out = std::process::Command::new(bin)
        .args([
            "status",
            "--db",
            db_path.to_str().unwrap(),
            "--rules-md",
            rules_path.to_str().unwrap(),
            "--scope",
            "space:personal/proj:alpha",
            "--all-projects",
            "--json",
        ])
        .output()?;
    assert!(status_out.status.success());
    let status_json: Value = serde_json::from_slice(&status_out.stdout)?;
    assert_eq!(status_json["rules_md_exists"], json!(true));
    assert_eq!(status_json["database"]["scopes_total"], json!(2));
    assert_eq!(status_json["database"]["events_total"], json!(2));
    assert_eq!(status_json["database"]["items_standing_rules"], json!(1));
    assert_eq!(status_json["active_scopes"]["events_total"], json!(2));
    Ok(())
}
