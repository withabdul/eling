use serde_json::{json, Value};
use std::path::Path;
use std::time::{Duration, Instant};

use crate::core::domain::ScopeUri;
use crate::core::error::Result;
use crate::core::fast_path::write_rules_file;
use crate::hooks::adapter::{normalize_common_input, parse_stdin_value};
use crate::hooks::{
    read_transcript_delta, resolve_hook_context, HookContext, HookEventKind, HookHarness,
    TranscriptEntry,
};
use crate::server::api::{HookRequest, HookResponse, ScopeSelector};
use crate::store::MemoryStore;

use super::RemoteClient;

const MAX_BATCH_BYTES: usize = 4 * 1024 * 1024;
const UPLOAD_BUDGET: Duration = Duration::from_millis(800);

pub struct RemoteHookCall<'a> {
    pub client: &'a RemoteClient,
    pub ctx: &'a HookContext,
    pub scope_override: Option<&'a ScopeUri>,
    pub cursor_db_path: &'a Path,
}

pub fn run_remote_hook(
    harness: HookHarness,
    event: HookEventKind,
    raw_stdin: &str,
    call: &RemoteHookCall<'_>,
) -> Result<Value> {
    match send_hook(harness, event, raw_stdin, call) {
        Ok(output) => Ok(output),
        Err(err) if harness == HookHarness::Hermes => Err(err),
        Err(err) => {
            eprintln!("eling warning: remote hook skipped: {err}");
            Ok(neutral_output(harness, event))
        }
    }
}

fn send_hook(
    harness: HookHarness,
    event: HookEventKind,
    raw_stdin: &str,
    call: &RemoteHookCall<'_>,
) -> Result<Value> {
    let payload = parse_stdin_value(raw_stdin);
    let common = normalize_common_input(&payload);
    let resolved = resolve_hook_context(&common, call.ctx, call.scope_override);
    let request = HookRequest {
        scope: ScopeSelector::from_resolved(&resolved, &resolved.read_scopes),
        harness,
        event,
        payload,
        transcript: Vec::new(),
    };

    let transcript_path = common
        .transcript_path
        .as_deref()
        .filter(|path| Path::new(path).is_file())
        .filter(|_| stop_reads_transcript(harness, event, &request.payload));
    match transcript_path {
        Some(path) => send_transcript(call, request, path),
        None => post_hook(call, &request),
    }
}

fn send_transcript(
    call: &RemoteHookCall<'_>,
    mut request: HookRequest,
    transcript_path: &str,
) -> Result<Value> {
    let cursors = MemoryStore::open(call.cursor_db_path)?;
    let cursor_key = format!("{}|{transcript_path}", call.client.base_url());
    let cursor = cursors.get_transcript_cursor(&cursor_key)?;
    let Some(delta) = read_transcript_delta(transcript_path, cursor)? else {
        return post_hook(call, &request);
    };

    let mut batches = split_batches(delta.entries, MAX_BATCH_BYTES)
        .into_iter()
        .peekable();
    if batches.peek().is_none() {
        let output = post_hook(call, &request)?;
        cursors.set_transcript_cursor(&cursor_key, delta.next_cursor)?;
        return Ok(output);
    }
    let started = Instant::now();
    let mut output = json!({});
    while let Some(batch) = batches.next() {
        request.transcript = batch;
        output = post_hook(call, &request)?;
        let next_cursor = batches
            .peek()
            .and_then(|next| next.first())
            .map_or(delta.next_cursor, |entry| entry.offset);
        cursors.set_transcript_cursor(&cursor_key, next_cursor)?;
        if started.elapsed() >= UPLOAD_BUDGET {
            break;
        }
    }
    Ok(output)
}

fn post_hook(call: &RemoteHookCall<'_>, request: &HookRequest) -> Result<Value> {
    let response: HookResponse = call.client.post("/v1/hook", request)?;
    if let (Some(path), Some(markdown)) = (
        call.ctx.rules_md_path.as_deref(),
        response.rules_markdown.as_deref(),
    ) {
        if let Err(err) = write_rules_if_changed(path, markdown) {
            eprintln!("eling warning: failed to update {}: {err}", path.display());
        }
    }
    Ok(response.output)
}

fn write_rules_if_changed(path: &Path, markdown: &str) -> Result<()> {
    if std::fs::read_to_string(path).is_ok_and(|current| current == markdown) {
        return Ok(());
    }
    write_rules_file(path, markdown)
}

pub(super) fn split_batches(
    entries: Vec<TranscriptEntry>,
    max_bytes: usize,
) -> Vec<Vec<TranscriptEntry>> {
    let mut batches: Vec<Vec<TranscriptEntry>> = Vec::new();
    let mut batch_bytes = 0;
    for entry in entries {
        let size = entry.content.len();
        match batches.last_mut() {
            Some(batch) if batch_bytes + size <= max_bytes => {
                batch_bytes += size;
                batch.push(entry);
            }
            _ => {
                batch_bytes = size;
                batches.push(vec![entry]);
            }
        }
    }
    batches
}

pub(super) fn stop_reads_transcript(
    harness: HookHarness,
    event: HookEventKind,
    payload: &Value,
) -> bool {
    if event != HookEventKind::Stop {
        return false;
    }
    let field = |key: &str| payload.get(key).and_then(Value::as_str);
    match harness {
        HookHarness::Antigravity => {
            field("terminationReason").unwrap_or("NO_TOOL_CALL") == "NO_TOOL_CALL"
        }
        HookHarness::Cursor => field("status")
            .unwrap_or("completed")
            .eq_ignore_ascii_case("completed"),
        HookHarness::Codex | HookHarness::Hermes => {
            payload.get("turns").is_none()
                && field("user_content").is_none()
                && field("assistant_content").is_none()
        }
    }
}

pub(super) fn neutral_output(harness: HookHarness, event: HookEventKind) -> Value {
    match (harness, event) {
        (HookHarness::Cursor, HookEventKind::PreInvocation) => json!({ "continue": true }),
        (HookHarness::Antigravity, HookEventKind::Stop) => json!({ "decision": "stop" }),
        _ => json!({}),
    }
}
