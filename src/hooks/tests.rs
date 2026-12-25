use std::path::PathBuf;

use crate::core::domain::{ActorRole, NewEvent, ScopeUri, VerificationStatus};
use crate::core::error::Result;
use crate::http::embedder::Embedder;
use crate::store::MemoryStore;

use super::*;

#[test]
fn session_start_returns_empty_object_without_spawning_when_disabled() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: ScopeUri::default_personal("eling"),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Pending unconsolidated memory event".to_string(),
        occurred_at: None,
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;

    let mut ctx = HookContext::new(PathBuf::from("unused.db"), None);
    ctx.spawn_sleep = false;
    let out = handle_session_start(&store, &CommonHookInput::default(), &ctx)?;
    assert_eq!(out, serde_json::json!({}));
    Ok(())
}

#[test]
fn system_pid_alive_detects_current_and_absent_pids() {
    assert!(!system_pid_alive(0));
    assert!(system_pid_alive(std::process::id()));
    assert!(!system_pid_alive(999_999_999));
}

#[test]
fn format_tool_receipt_only_matches_actual_verification_commands() {
    let valid = [
        "cargo clippy --all-targets",
        "rtk cargo test",
        "bun test",
        "npm run build",
        "pytest tests/unit",
        "RUST_LOG=info cargo check",
    ];
    for cmd in valid {
        let args = serde_json::json!({ "CommandLine": cmd });
        assert!(
            format_tool_receipt("run_command", Some(&args)).is_some(),
            "expected receipt for: {cmd}"
        );
    }

    let invalid = [
        "rtk rg -n \"tests\" src tests examples",
        "$env:GH_TOK = (gh auth token); bun -e \"const h = {'User-Agent':'eling-ci-check'}\"",
        "Test-Path \"C:\\Program Files\\LibreOffice\\program\\soffice.exe\"",
        "rustfmt --edition 2021 tests/core_tests/sleep.rs; git add tests/core_tests/sleep.rs",
        "python \"C:\\Users\\hp\\scratch\\build_doc.py\"",
    ];
    for cmd in invalid {
        let args = serde_json::json!({ "CommandLine": cmd });
        assert!(
            format_tool_receipt("run_command", Some(&args)).is_none(),
            "did not expect receipt for: {cmd}"
        );
    }
}

struct PanicEmbedder;

impl Embedder for PanicEmbedder {
    fn model_name(&self) -> &str {
        "panic-embedder"
    }

    fn embed_query(&self, _text: &str) -> Result<Option<Vec<f32>>> {
        panic!("cursor pre-invocation must not invoke embedder");
    }

    fn embed_documents(&self, _texts: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        panic!("cursor pre-invocation must not invoke embedder");
    }
}

#[test]
fn cursor_pre_invocation_runs_fast_path_without_recall_or_injection_writes() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");
    store.append_event(NewEvent {
        session_id: "seed".to_string(),
        scope_uri: scope.clone(),
        author_id: "me".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Existing database fact about sqlite wal mode".to_string(),
        occurred_at: None,
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;

    let mut ctx = HookContext::new(PathBuf::from("unused.db"), None);
    ctx.spawn_sleep = false;
    let dispatch = HookDispatch {
        store: &store,
        embedder: &PanicEmbedder,
        ctx: &ctx,
        scope_override: Some(&scope),
    };

    let query_payload = serde_json::json!({
        "conversation_id": "conv-cursor-1",
        "prompt": "What database mode are we using?"
    })
    .to_string();
    let out = dispatch_hook(
        HookHarness::Cursor,
        HookEventKind::PreInvocation,
        &query_payload,
        &dispatch,
    )?;
    assert_eq!(out, serde_json::json!({ "continue": true }));
    assert!(store.get_injected_ids("conv-cursor-1")?.is_empty());

    let remember_payload = serde_json::json!({
        "conversation_id": "conv-cursor-1",
        "prompt": "Remember that we always run bun test before pushing"
    })
    .to_string();
    let out2 = dispatch_hook(
        HookHarness::Cursor,
        HookEventKind::PreInvocation,
        &remember_payload,
        &dispatch,
    )?;
    assert_eq!(out2, serde_json::json!({ "continue": true }));
    assert!(store.get_injected_ids("conv-cursor-1")?.is_empty());
    let rules = store.list_all_active_standing_rules(10)?;
    assert_eq!(rules.len(), 1);
    Ok(())
}

#[test]
fn sanitize_transcript_preserves_text_after_unclosed_xml_tag() {
    let input = "Check <SYSTEM_MESSAGE> format in logs and keep this tail";
    assert_eq!(sanitize_transcript_content(input), input);

    let paired = "Before <SYSTEM_MESSAGE>hidden</SYSTEM_MESSAGE> After";
    assert_eq!(sanitize_transcript_content(paired), "Before  After");
}

#[test]
fn transcript_delta_tracks_raw_byte_offsets_across_invalid_utf8() -> Result<()> {
    use std::io::Write;

    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("transcript.jsonl");

    let mut line1 = b"{\"role\":\"user\",\"content\":\"bad ".to_vec();
    line1.push(0xFF);
    line1.extend_from_slice(b" utf8\"}\n");
    let line2 = b"{\"role\":\"user\",\"content\":\"second clean line\"}\n";
    let expected_line2_offset = line1.len() as u64;

    {
        let mut f = std::fs::File::create(&path)?;
        f.write_all(&line1)?;
        f.write_all(line2)?;
    }

    let ingested = ingest_transcript_delta(
        &store,
        path.to_str().expect("utf8 path"),
        "sess-utf8",
        &scope,
    )?;
    assert_eq!(ingested, 2);

    let expected_key = format!("sess-utf8:offset:{expected_line2_offset}");
    let dup = store.append_event(NewEvent {
        session_id: "sess-utf8".to_string(),
        scope_uri: scope,
        author_id: "me".to_string(),
        actor_role: ActorRole::User,
        content_raw: "second clean line".to_string(),
        occurred_at: None,
        verification_status: VerificationStatus::Unverified,
        idempotency_key: Some(expected_key),
    })?;
    assert_eq!(dup.content_raw, "second clean line");
    assert_eq!(store.store_stats(None)?.events_total, 2);
    Ok(())
}

struct NoopEmbedder;

impl Embedder for NoopEmbedder {
    fn model_name(&self) -> &str {
        "noop-embedder"
    }

    fn embed_query(&self, _text: &str) -> Result<Option<Vec<f32>>> {
        Ok(None)
    }

    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        Ok(vec![None; texts.len()])
    }
}

#[test]
fn hermes_hooks_support_prefetch_stop_and_post_tool_use() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");
    let mut ctx = HookContext::new(PathBuf::from("unused.db"), None);
    ctx.spawn_sleep = false;
    let dispatch = HookDispatch {
        store: &store,
        embedder: &NoopEmbedder,
        ctx: &ctx,
        scope_override: Some(&scope),
    };

    let stop_payload = serde_json::json!({
        "session_id": "hermes-1",
        "turn_index": 1,
        "user_content": "We deploy the Hermes integration via SQLite WAL mode.",
        "assistant_content": "Noted, using SQLite WAL mode for Hermes memory."
    })
    .to_string();
    let stop_out = dispatch_hook(
        HookHarness::Hermes,
        HookEventKind::Stop,
        &stop_payload,
        &dispatch,
    )?;
    assert_eq!(stop_out["ingested"], 2);

    let dup_out = dispatch_hook(
        HookHarness::Hermes,
        HookEventKind::Stop,
        &stop_payload,
        &dispatch,
    )?;
    assert_eq!(dup_out["ingested"], 2);
    assert_eq!(store.store_stats(None)?.events_total, 2);

    let pre_payload = serde_json::json!({
        "session_id": "hermes-2",
        "query": "What mode do we use for Hermes SQLite?"
    })
    .to_string();
    let pre_out = dispatch_hook(
        HookHarness::Hermes,
        HookEventKind::PreInvocation,
        &pre_payload,
        &dispatch,
    )?;
    let context = pre_out["context"].as_str().unwrap_or("");
    assert!(context.contains("SQLite WAL mode"));

    let tool_payload = serde_json::json!({
        "task_id": "hermes-2",
        "tool_name": "terminal",
        "call_id": "term-1",
        "args": { "command": "cargo clippy --all-targets" },
        "result": { "exit_code": 0, "output": "ok" }
    })
    .to_string();
    let tool_out = dispatch_hook(
        HookHarness::Hermes,
        HookEventKind::PostToolUse,
        &tool_payload,
        &dispatch,
    )?;
    assert_eq!(tool_out, serde_json::json!({}));
    assert_eq!(store.store_stats(None)?.events_total, 3);
    Ok(())
}

#[test]
fn tool_receipts_and_failures_redact_secrets_before_truncation() -> Result<()> {
    let long_jwt = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwMTIzNDU2Nzg5MCIsIm5hbWUiOiJ0ZXN0In0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
    let receipt = format_tool_receipt(
        "run_command",
        Some(&serde_json::json!({
            "CommandLine": format!("DB_PASS=secretPass99 cargo test -- --header 'Bearer {long_jwt}'")
        })),
    )
    .expect("receipt present");
    assert!(!receipt.contains("secretPass99"));
    assert!(!receipt.contains("eyJhbGci"));
    assert!(receipt.contains("[REDACTED:env_secret]"));
    assert!(receipt.contains("[REDACTED:auth_header]"));

    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::parse("space:personal/proj:hooksec")?;
    let fail_input = PostToolUseInput {
        common: CommonHookInput {
            conversation_id: Some("conv-sec".to_string()),
            ..CommonHookInput::default()
        },
        tool_call: Some(ToolCallPayload {
            id: Some("call-1".to_string()),
            name: Some("bash".to_string()),
            args: Some(serde_json::json!({
                "command": "curl -H 'Authorization: Bearer tok_fail_secret_12345' https://api.example.com"
            })),
        }),
        error: Some(
            "failed connecting to postgres://admin:failPass88@db.local:5432/app".to_string(),
        ),
        step_idx: Some(1),
    };
    handle_post_tool_use(&store, &fail_input, Some(&scope))?;
    let events = store.recent_events(&scope, 5)?;
    assert_eq!(events.len(), 1);
    assert!(!events[0].content_raw.contains("tok_fail_secret_12345"));
    assert!(!events[0].content_raw.contains("failPass88"));
    assert!(events[0].content_raw.contains("[REDACTED:auth_header]"));
    assert!(events[0]
        .content_raw
        .contains("[REDACTED:connection_string]"));
    Ok(())
}

#[test]
fn codex_rollout_lines_are_ingested_without_injected_context() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("rollout.jsonl");
    let line = |role: &str, kind: &str, text: &str| {
        serde_json::json!({
            "timestamp": "2026-12-20T09:00:00Z",
            "type": "response_item",
            "payload": {
                "type": "message",
                "role": role,
                "content": [{ "type": kind, "text": text }]
            }
        })
        .to_string()
    };
    let lines = [
        serde_json::json!({ "type": "session_meta", "payload": { "id": "s1" } }).to_string(),
        line("developer", "input_text", "Sandbox instructions"),
        line(
            "user",
            "input_text",
            "<environment_context>\n</environment_context>",
        ),
        line("user", "input_text", "We store invoices in Postgres"),
        line("assistant", "output_text", "Invoices now use Postgres"),
    ];
    std::fs::write(&path, lines.join("\n") + "\n")?;

    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");
    let path = path.to_string_lossy();
    let ingested = ingest_transcript_delta_with_author(&store, &path, "s1", &scope, "me")?;
    assert_eq!(ingested, 2);
    let mut contents: Vec<String> = store
        .timeline(&scope, None, None, 10)?
        .into_iter()
        .map(|event| event.content_raw)
        .collect();
    contents.sort();
    assert_eq!(
        contents,
        ["Invoices now use Postgres", "We store invoices in Postgres"]
    );
    Ok(())
}

#[test]
fn codex_stop_accepts_inline_turns_once() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");
    let mut ctx = HookContext::new(PathBuf::from("unused.db"), None);
    ctx.spawn_sleep = false;
    let dispatch = HookDispatch {
        store: &store,
        embedder: &PanicEmbedder,
        ctx: &ctx,
        scope_override: Some(&scope),
    };
    let payload = serde_json::json!({
        "session_id": "open-1",
        "turns": [
            { "role": "user", "content": "Use Drizzle for migrations", "turn_index": 4 },
            { "role": "assistant", "content": "Drizzle migrations are ready", "turn_index": 5 }
        ]
    })
    .to_string();
    for _ in 0..2 {
        let out = dispatch_hook(HookHarness::Codex, HookEventKind::Stop, &payload, &dispatch)?;
        assert_eq!(out, serde_json::json!({}));
    }
    assert_eq!(store.timeline(&scope, None, None, 10)?.len(), 2);
    Ok(())
}

#[test]
fn cursor_session_start_returns_standing_rules_for_the_active_scope() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");
    let mut ctx = HookContext::new(PathBuf::from("unused.db"), None);
    ctx.spawn_sleep = false;
    let dispatch = HookDispatch {
        store: &store,
        embedder: &PanicEmbedder,
        ctx: &ctx,
        scope_override: Some(&scope),
    };
    let start = HookEventKind::SessionStart;
    let empty = dispatch_hook(HookHarness::Cursor, start, "{}", &dispatch)?;
    assert_eq!(empty, serde_json::json!({}));

    let prompt = serde_json::json!({ "prompt": "Always run bun test before pushing" }).to_string();
    dispatch_hook(
        HookHarness::Cursor,
        HookEventKind::PreInvocation,
        &prompt,
        &dispatch,
    )?;
    let out = dispatch_hook(HookHarness::Cursor, start, "{}", &dispatch)?;
    let context = out["additional_context"].as_str().unwrap_or_default();
    assert!(context.contains("run bun test before pushing"));
    Ok(())
}

#[test]
fn incomplete_transcript_line_is_read_after_it_is_finished() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("partial.jsonl");
    let line = r#"{"role":"user","content":"We moved the queue to Redis"}"#;
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");
    let ingest =
        || ingest_transcript_delta_with_author(&store, &path.to_string_lossy(), "p1", &scope, "me");
    std::fs::write(&path, &line[..20])?;
    assert_eq!(ingest()?, 0);
    std::fs::write(&path, line)?;
    assert_eq!(ingest()?, 1);
    Ok(())
}
