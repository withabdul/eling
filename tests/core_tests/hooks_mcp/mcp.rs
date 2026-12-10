use serde_json::{json, Value};
use std::io::BufReader;
use tempfile::tempdir;

use eling::core::config::{write_workspace_config, WorkspaceConfig};
use eling::core::domain::{ActorRole, NewEvent, ScopeUri, VerificationStatus};
use eling::core::error::Result;
use eling::hooks::{
    handle_pre_invocation, handle_stop, CommonHookInput, HookContext, PreInvocationInput,
    StopHookInput,
};
use eling::http::embedder::NoopEmbedder;
use eling::mcp::McpServer;
use eling::store::MemoryStore;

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
            redaction: None,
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
