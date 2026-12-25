use std::path::PathBuf;
use std::time::Duration;

use serde_json::json;

use crate::core::domain::ActorRole;
use crate::hooks::{HookContext, HookEventKind, HookHarness, TranscriptEntry};

use super::hook::{split_batches, stop_reads_transcript};
use super::{run_remote_hook, RemoteClient, RemoteConfig, RemoteHookCall};

fn entry(offset: u64, content: &str) -> TranscriptEntry {
    TranscriptEntry {
        offset,
        actor_role: ActorRole::User,
        content: content.to_string(),
        occurred_at: None,
    }
}

fn config(url: &str, token: &str) -> crate::core::error::Result<Option<RemoteConfig>> {
    RemoteConfig::from_values(Some(url.to_string()), Some(token.to_string()))
}

#[test]
fn config_requires_a_http_url_and_a_token() {
    assert!(matches!(config("", "secret"), Ok(None)));
    assert!(config("memory.example.com", "secret").is_err());
    assert!(config("https://memory.example.com", " ").is_err());
    let parsed = config("https://memory.example.com/", " secret ")
        .ok()
        .flatten()
        .expect("remote config");
    assert_eq!(parsed.base_url, "https://memory.example.com");
    assert_eq!(parsed.token, "secret");
}

#[test]
fn batches_respect_the_size_limit_and_keep_large_entries() {
    let batches = split_batches(
        vec![entry(0, "aaaa"), entry(1, "bbbb"), entry(2, "cccccccccccc")],
        8,
    );
    let offsets: Vec<Vec<u64>> = batches
        .iter()
        .map(|batch| batch.iter().map(|item| item.offset).collect())
        .collect();
    assert_eq!(offsets, vec![vec![0, 1], vec![2]]);
}

#[test]
fn transcript_is_kept_when_the_turn_did_not_finish() {
    let stop = HookEventKind::Stop;
    let reads = |harness, payload| stop_reads_transcript(harness, stop, &payload);
    assert!(reads(HookHarness::Antigravity, json!({})));
    assert!(!reads(
        HookHarness::Antigravity,
        json!({ "terminationReason": "USER_CANCELED" })
    ));
    assert!(!reads(HookHarness::Cursor, json!({ "status": "aborted" })));
    assert!(!reads(HookHarness::Hermes, json!({ "turns": [] })));
    assert!(reads(HookHarness::Codex, json!({})));
}

#[test]
fn unreachable_server_fails_open_except_for_hermes() {
    let remote = RemoteConfig {
        base_url: "http://127.0.0.1:1".to_string(),
        token: "secret".to_string(),
    };
    let client = RemoteClient::new(&remote, Duration::from_secs(1));
    let ctx = HookContext::new(PathBuf::from("unused.db"), None);
    let cursor_db_path = PathBuf::from("unused.db");
    let call = RemoteHookCall {
        client: &client,
        ctx: &ctx,
        scope_override: None,
        cursor_db_path: &cursor_db_path,
    };
    let event = HookEventKind::PreInvocation;
    let cursor = run_remote_hook(HookHarness::Cursor, event, "{}", &call);
    assert_eq!(cursor.ok(), Some(json!({ "continue": true })));
    assert!(run_remote_hook(HookHarness::Hermes, event, "{}", &call).is_err());
}
