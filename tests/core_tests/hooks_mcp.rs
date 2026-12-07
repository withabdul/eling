use serde_json::{json, Value};
use std::io::{BufReader, Write};
use tempfile::tempdir;

use eling::core::domain::{
    ItemType, NewEvent, NewMemoryItem, RecallQuery, ScopeUri, VerificationStatus,
};
use eling::core::error::Result;
use eling::hooks::{
    handle_post_tool_use, handle_pre_invocation, handle_stop, sanitize_transcript_content,
    CommonHookInput, HookContext, PostToolUseInput, PreInvocationInput, StopHookInput,
    ToolCallPayload,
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
fn mcp_stdio_protocol_serves_initialize_list_and_four_tools() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");
    store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        content_raw: "Project eling stores SQLite WAL database in PLUGIN_DATA".to_string(),
        occurred_at: Some("2026-12-06T10:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;

    let server = McpServer::new(&store, &NoopEmbedder, scope, None);
    let requests = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"memory_search","arguments":{"query":"PLUGIN_DATA"}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"memory_timeline","arguments":{"limit":5}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"memory_grep","arguments":{"pattern":"SQLite*PLUGIN_DATA"}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"memory_forget","arguments":{"query":"PLUGIN_DATA"}}}),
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

    assert_eq!(responses.len(), 6);
    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "eling");
    assert_eq!(
        responses[1]["result"]["tools"].as_array().map(Vec::len),
        Some(4)
    );
    assert!(responses[2]["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .contains("PLUGIN_DATA"));
    assert!(responses[3]["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .contains("MEMORY TIMELINE"));
    assert!(responses[4]["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .contains("MEMORY GREP MATCHES"));
    assert!(responses[5]["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .contains("deleted_events=1"));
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
