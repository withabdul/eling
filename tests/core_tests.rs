mod common;

use serde_json::{json, Value};
use std::io::{BufReader, Write};
use tempfile::tempdir;

use common::KeywordEmbedder;
use eling::core::domain::{
    CandidateKind, ItemStatus, ItemType, NewEvent, NewMemoryItem, RecallQuery, ScopeUri,
    VerificationStatus,
};
use eling::core::error::Result;
use eling::core::fast_path::{
    detect_directive, execute_fast_path, FastPathDirective, FastPathOutcome,
};
use eling::hooks::{
    handle_post_tool_use, handle_pre_invocation, handle_stop, sanitize_transcript_content,
    CommonHookInput, HookContext, PostToolUseInput, PreInvocationInput, StopHookInput,
    ToolCallPayload,
};
use eling::http::embedder::{Embedder, NoopEmbedder};
use eling::mcp::McpServer;
use eling::retrieval::HybridRetriever;
use eling::sleep::{ConsolidatorConfig, HeuristicConsolidator, SleepConsolidator};
use eling::store::MemoryStore;

const FAKE_EMBEDDER: KeywordEmbedder = KeywordEmbedder::new(
    "fake-embeddinggemma-2",
    [
        &["database", "sqlite", "postgres"],
        &["auth", "oauth", "jwt"],
        &["deploy", "docker", "ci"],
        &["rust", "cargo", "clippy"],
    ],
);

#[test]
fn store_appends_verbatim_events_with_sha256_and_idempotency() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");

    let first = store.append_event(NewEvent {
        session_id: "sess-1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        content_raw: "Use SQLite WAL mode for local persistence.".to_string(),
        occurred_at: Some("2026-12-06T08:00:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: Some("idem-1".to_string()),
    })?;

    let duplicate = store.append_event(NewEvent {
        session_id: "sess-1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        content_raw: "Use SQLite WAL mode for local persistence.".to_string(),
        occurred_at: Some("2026-12-06T08:00:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: Some("idem-1".to_string()),
    })?;

    assert_eq!(first.id, duplicate.id);
    assert_eq!(first.seq_no, duplicate.seq_no);
    assert_eq!(first.sha256.len(), 64);

    let timeline = store.timeline(&scope, None, None, 10)?;
    assert_eq!(timeline.len(), 1);
    Ok(())
}

#[test]
fn store_enforces_verifier_gate_on_procedural_skills() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");

    let unverified = store.insert_item(NewMemoryItem {
        item_type: ItemType::ProceduralSkill,
        scope_uri: scope.clone(),
        content: "Run cargo test with --all-targets".to_string(),
        source_event_ids: vec![],
        valid_from: None,
        valid_to: None,
        supersedes_id: None,
        confidence: 0.9,
        verification_status: VerificationStatus::Unverified,
    });
    assert!(unverified.is_err());

    let verified = store.insert_item(NewMemoryItem {
        item_type: ItemType::ProceduralSkill,
        scope_uri: scope,
        content: "Run cargo test with --all-targets".to_string(),
        source_event_ids: vec![],
        valid_from: None,
        valid_to: None,
        supersedes_id: None,
        confidence: 0.95,
        verification_status: VerificationStatus::ToolVerified,
    })?;
    assert_eq!(verified.status, ItemStatus::Active);
    Ok(())
}

#[test]
fn store_resolves_supersedes_chain_and_repairs_stale_lineage() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");

    let evt_old = store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        content_raw: "Our API port is 8080".to_string(),
        occurred_at: Some("2026-12-01T10:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;

    let old_fact = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        content: "API port is 8080".to_string(),
        source_event_ids: vec![evt_old.id.clone()],
        valid_from: Some("2026-12-01T10:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.9,
        verification_status: VerificationStatus::UserConfirmed,
    })?;

    let derived_note = store.insert_item(NewMemoryItem {
        item_type: ItemType::EpisodicNote,
        scope_uri: scope.clone(),
        content: "Configure nginx upstream to localhost:8080".to_string(),
        source_event_ids: vec![evt_old.id.clone()],
        valid_from: Some("2026-12-01T10:05:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.8,
        verification_status: VerificationStatus::Unverified,
    })?;

    let new_fact = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope,
        content: "API port is 9090".to_string(),
        source_event_ids: vec![],
        valid_from: Some("2026-12-05T10:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: Some(old_fact.id.clone()),
        confidence: 1.0,
        verification_status: VerificationStatus::UserConfirmed,
    })?;

    let repaired = store.repair_stale_descendants(&evt_old.id)?;
    assert_eq!(repaired, 1);

    let fetched_old = store.get_item(&old_fact.id)?.expect("old item exists");
    let fetched_derived = store
        .get_item(&derived_note.id)?
        .expect("derived item exists");
    let fetched_new = store.get_item(&new_fact.id)?.expect("new item exists");

    assert_eq!(fetched_old.status, ItemStatus::Superseded);
    assert_eq!(
        fetched_old.valid_to.as_deref(),
        Some("2026-12-05T10:00:00Z")
    );
    assert_eq!(fetched_derived.status, ItemStatus::Superseded);
    assert_eq!(fetched_new.status, ItemStatus::Active);
    Ok(())
}

#[test]
fn hybrid_rrf_fuses_fts_and_dense_vectors_with_scope_isolation() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope_alpha = ScopeUri::parse("user:me/proj:alpha")?;
    let scope_beta = ScopeUri::parse("user:me/proj:beta")?;

    let evt_alpha = store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope_alpha.clone(),
        author_id: "user".to_string(),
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
        content_raw: "Rust clippy runs in GitHub CI with warnings denied".to_string(),
        occurred_at: Some("2026-12-05T10:00:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;
    store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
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
fn fast_path_handles_multilingual_remember_forget_and_preserves_other_scopes() -> Result<()> {
    let dir = tempdir()?;
    let rules_path = dir.path().join("rules").join("AGENTS.md");
    let store = MemoryStore::open_in_memory()?;
    let scope_eling = ScopeUri::default_personal("eling");
    let scope_org = ScopeUri::parse("org:acme/proj:core")?;

    assert_eq!(
        detect_directive("Remember when we deployed yesterday?"),
        FastPathDirective::None
    );

    let org_outcome = execute_fast_path(
        &store,
        &scope_org,
        "s0",
        "Always sign release artifacts with Sigstore",
        Some(&rules_path),
    )?;
    assert!(matches!(org_outcome, FastPathOutcome::Remembered { .. }));

    let outcome = execute_fast_path(
        &store,
        &scope_eling,
        "s1",
        "Always run builds on GitHub CI instead of local machine",
        Some(&rules_path),
    )?;
    assert!(matches!(outcome, FastPathOutcome::Remembered { .. }));

    let rules_content = std::fs::read_to_string(&rules_path)?;
    assert!(rules_content.contains("Always run builds on GitHub CI"));
    assert!(rules_content.contains("Always sign release artifacts with Sigstore"));
    assert!(rules_content.len() <= 20_000);

    let forget_outcome = execute_fast_path(
        &store,
        &scope_eling,
        "s1",
        "Lupakan GitHub CI",
        Some(&rules_path),
    )?;
    assert!(matches!(forget_outcome, FastPathOutcome::Forgotten { .. }));

    let updated_rules = std::fs::read_to_string(&rules_path)?;
    assert!(!updated_rules.contains("GitHub CI"));
    assert!(updated_rules.contains("Always sign release artifacts with Sigstore"));
    Ok(())
}

#[test]
fn sleep_consolidator_respects_lease_lock_and_backfills_vectors() -> Result<()> {
    let dir = tempdir()?;
    let rules_path = dir.path().join("AGENTS.md");
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");

    store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        content_raw: "ok".to_string(),
        occurred_at: Some("2026-12-06T08:00:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;
    store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        content_raw: "Yesterday we switched to Rust for the SQLite memory engine".to_string(),
        occurred_at: Some("2026-12-06T08:05:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;

    assert!(store.try_acquire_lease("sleep_consolidator", 9999, 120, |_| true)?);

    let config = ConsolidatorConfig::new(scope.clone(), Some(rules_path));
    let consolidator =
        SleepConsolidator::new(&store, &HeuristicConsolidator, &FAKE_EMBEDDER, config);

    let blocked = consolidator.run_once(1001, |_| true)?;
    assert!(!blocked.acquired_lease);
    assert_eq!(blocked.events_processed, 0);

    let recovered = consolidator.run_once(1001, |pid| pid != 9999)?;
    assert!(recovered.acquired_lease);
    assert_eq!(recovered.events_processed, 2);
    assert_eq!(recovered.items_created, 1);
    assert!(recovered.vectors_backfilled >= 2);
    assert!(recovered.rules_synced);
    assert_eq!(store.unconsolidated_token_count()?, 0);

    let facts = store.list_active_items_by_type(&scope, ItemType::SemanticFact, 10)?;
    assert_eq!(facts.len(), 1);
    assert!(facts[0].content.contains("[ref:yesterday=2026-12-05]"));
    Ok(())
}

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

#[test]
fn rspm_captures_tool_errors_clusters_and_prunes_duplicates() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling-rspm");
    let common = CommonHookInput {
        conversation_id: Some("conv-rspm".to_string()),
        workspace_paths: Some(vec!["D:/withabdul/projects/eling-rspm".to_string()]),
        ..CommonHookInput::default()
    };

    for step in 1..=3 {
        let _ = handle_post_tool_use(
            &store,
            &PostToolUseInput {
                common: common.clone(),
                tool_call: Some(ToolCallPayload {
                    id: Some(format!("call-{step}")),
                    name: Some("run_command".to_string()),
                    args: Some(json!({"CommandLine": "cargo clippy --all-targets"})),
                }),
                step_idx: Some(step),
                error: Some("linker cc not found on PATH".to_string()),
            },
            Some(&scope),
        )?;
    }

    assert_eq!(store.list_events_by_author("tool_error", 20)?.len(), 3);

    let config = ConsolidatorConfig::new(scope.clone(), None);
    let consolidator =
        SleepConsolidator::new(&store, &HeuristicConsolidator, &NoopEmbedder, config);
    let report = consolidator.run_once(4242, |_| false)?;

    assert_eq!(report.failures_distilled, 1);
    assert_eq!(report.failed_events_pruned, 2);
    assert_eq!(store.list_events_by_author("tool_error", 20)?.len(), 1);

    let skills = store.list_active_items_by_type(&scope, ItemType::ProceduralSkill, 10)?;
    assert_eq!(skills.len(), 1);
    assert!(skills[0].content.contains("Avoid repeated failure (3x)"));
    assert!(skills[0].content.contains("linker cc not found"));
    Ok(())
}

#[test]
fn sleep_folds_same_day_episodic_notes_and_decays_stale_items() -> Result<()> {
    use eling::core::domain::RelationKind;

    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling-fold");

    let e1 = store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        content_raw: "Investigated PhoenixWorker timeout during webhook sync".to_string(),
        occurred_at: Some("2026-12-06T08:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;
    let e2 = store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        content_raw: "Adjusted PhoenixWorker retry backoff to 2 seconds".to_string(),
        occurred_at: Some("2026-12-06T09:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;

    let n1 = store.insert_item(NewMemoryItem {
        item_type: ItemType::EpisodicNote,
        scope_uri: scope.clone(),
        content: "PhoenixWorker timed out during webhook sync".to_string(),
        source_event_ids: vec![e1.id.clone()],
        valid_from: Some("2026-12-06T08:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.8,
        verification_status: VerificationStatus::UserConfirmed,
    })?;
    let n2 = store.insert_item(NewMemoryItem {
        item_type: ItemType::EpisodicNote,
        scope_uri: scope.clone(),
        content: "PhoenixWorker backoff raised to 2 seconds".to_string(),
        source_event_ids: vec![e2.id.clone()],
        valid_from: Some("2026-12-06T09:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.85,
        verification_status: VerificationStatus::UserConfirmed,
    })?;
    let entity = store.upsert_entity("PhoenixWorker", "entity", &scope)?;
    store.add_link(&n1.id, &entity.id, RelationKind::Mentions, &scope)?;
    store.add_link(&n2.id, &entity.id, RelationKind::Mentions, &scope)?;

    store.mark_events_consolidated(&[e1.id.clone(), e2.id.clone()], "2026-12-06T09:05:00Z")?;

    let config = ConsolidatorConfig::new(scope.clone(), None);
    let consolidator =
        SleepConsolidator::new(&store, &HeuristicConsolidator, &NoopEmbedder, config);
    let report = consolidator.run_once(5151, |_| false)?;
    assert_eq!(report.items_folded, 2);

    let active_notes = store.list_active_items_by_type(&scope, ItemType::EpisodicNote, 10)?;
    assert_eq!(active_notes.len(), 1);
    assert!(active_notes[0]
        .content
        .contains("[Folded 2 notes on 2026-12-06]"));
    assert!(active_notes[0].source_event_ids.contains(&e1.id));
    assert!(active_notes[0].source_event_ids.contains(&e2.id));

    let rule = store.insert_item(NewMemoryItem {
        item_type: ItemType::StandingRule,
        scope_uri: scope.clone(),
        content: "Always keep user-confirmed standing rules protected".to_string(),
        source_event_ids: vec![],
        valid_from: Some("2026-01-01T00:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.4,
        verification_status: VerificationStatus::UserConfirmed,
    })?;
    let unverified_note = store.insert_item(NewMemoryItem {
        item_type: ItemType::EpisodicNote,
        scope_uri: scope,
        content: "Low confidence transient scratch note".to_string(),
        source_event_ids: vec![],
        valid_from: Some("2026-01-01T00:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.38,
        verification_status: VerificationStatus::Unverified,
    })?;

    let decayed = store.decay_stale_items("2099-01-01T00:00:00Z", 0.85, 0.35)?;
    assert!(decayed >= 1);
    assert_eq!(
        store
            .get_item(&unverified_note.id)?
            .expect("note exists")
            .status,
        ItemStatus::Superseded
    );
    assert_eq!(
        store.get_item(&rule.id)?.expect("rule exists").status,
        ItemStatus::Active
    );
    Ok(())
}

#[test]
fn retrieval_fuses_entity_graph_sqe_near_dedupe_and_recent_turns() -> Result<()> {
    use eling::core::domain::RelationKind;
    use eling::retrieval::render_context_blocks;

    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling-ret");

    let item_a = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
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
        content_raw: "Primary database uses SQLite WAL persistence".to_string(),
        occurred_at: Some("2026-12-06T08:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;
    store.append_event(NewEvent {
        session_id: "s2".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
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
fn chunk_vectors_temporal_boost_facets_and_chunk_unlearning() -> Result<()> {
    use eling::core::chunking::chunk_event_content;
    use eling::store::ChunkVectorEntry;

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
        content_raw: dentist_session.clone(),
        occurred_at: Some("2023-05-06T10:00:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;
    let e_seattle = store.append_event(NewEvent {
        session_id: "sess-seattle-may".to_string(),
        scope_uri: scope.clone(),
        author_id: "session".to_string(),
        content_raw: seattle_session,
        occurred_at: Some("2023-05-14T10:00:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;
    let _e_old = store.append_event(NewEvent {
        session_id: "sess-dentist-jan".to_string(),
        scope_uri: scope.clone(),
        author_id: "session".to_string(),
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

    let mut facet_q = RecallQuery::new(
        "How many days passed between my visit to the dentist and my trip to Seattle?",
        scope.clone(),
    );
    facet_q.as_of = Some("2023-05-20T12:00:00Z".to_string());
    let facet_res = retriever.recall(&facet_q)?;
    let facet_ids: Vec<&str> = facet_res
        .raw_evidence
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert!(facet_ids.contains(&e_dentist.id.as_str()));
    assert!(facet_ids.contains(&e_seattle.id.as_str()));

    let forget_report = store.forget_matching("crown checkup", &scope)?;
    assert_eq!(forget_report.deleted_events, 1);
    assert!(store
        .search_chunk_vectors(&vec_one, &scope, 5, true)?
        .is_empty());
    Ok(())
}

#[test]
fn real_usage_defaults_reference_time_and_boosts_single_turn_user_events() -> Result<()> {
    use chrono::{Duration, SecondsFormat, Utc};

    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling-real-usage");

    let now = Utc::now();
    let yesterday_iso = (now - Duration::days(1)).to_rfc3339_opts(SecondsFormat::Secs, true);
    let old_iso = (now - Duration::days(45)).to_rfc3339_opts(SecondsFormat::Secs, true);

    let recent_user = store.append_event(NewEvent {
        session_id: "s-recent".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        content_raw: "Migrasi cache redis pembayaran tahap kedua".to_string(),
        occurred_at: Some(yesterday_iso.clone()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;
    let _old_user = store.append_event(NewEvent {
        session_id: "s-old".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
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
        content_raw: "OAuth JWT token rotation policy uses short keys".to_string(),
        occurred_at: Some(yesterday_iso.clone()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;
    let user_evt = store.append_event(NewEvent {
        session_id: "s-u".to_string(),
        scope_uri: scope_auth.clone(),
        author_id: "user".to_string(),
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
