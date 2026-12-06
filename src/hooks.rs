use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::domain::{sha256_hex, NewEvent, RecallQuery, ScopeUri, VerificationStatus};
use crate::embedder::Embedder;
use crate::error::Result;
use crate::fast_path::{execute_fast_path, FastPathOutcome};
use crate::retrieval::{render_context_blocks, HybridRetriever};
use crate::store::MemoryStore;

const DEFAULT_WATERMARK_TOKENS: i64 = 15_000;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommonHookInput {
    pub conversation_id: Option<String>,
    pub workspace_paths: Option<Vec<String>>,
    pub transcript_path: Option<String>,
    pub artifact_directory_path: Option<String>,
    pub model_name: Option<String>,
    pub last_user_input: Option<String>,
    pub hook_event_name: Option<String>,
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreInvocationInput {
    #[serde(flatten)]
    pub common: CommonHookInput,
    pub invocation_num: Option<u64>,
    pub initial_num_steps: Option<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopHookInput {
    #[serde(flatten)]
    pub common: CommonHookInput,
    pub execution_num: Option<u64>,
    pub termination_reason: Option<String>,
    pub error: Option<String>,
    pub fully_idle: Option<bool>,
    pub continuation_active: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallPayload {
    pub id: Option<String>,
    pub name: Option<String>,
    pub args: Option<Value>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostToolUseInput {
    #[serde(flatten)]
    pub common: CommonHookInput,
    pub tool_call: Option<ToolCallPayload>,
    pub step_idx: Option<u64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemMessageStep {
    pub system_message: SystemMessageBody,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemMessageBody {
    pub system_message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreInvocationOutput {
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub inject_steps: Vec<SystemMessageStep>,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub termination_behavior: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopHookOutput {
    pub decision: String,
}

#[derive(Debug, Clone)]
pub struct HookContext {
    pub db_path: PathBuf,
    pub rules_md_path: Option<PathBuf>,
    pub sleep_watermark_tokens: i64,
    pub spawn_sleep: bool,
}

impl HookContext {
    pub fn new(db_path: PathBuf, rules_md_path: Option<PathBuf>) -> Self {
        let watermark = std::env::var("ELING_SLEEP_WATERMARK_TOKENS")
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(DEFAULT_WATERMARK_TOKENS);
        Self {
            db_path,
            rules_md_path,
            sleep_watermark_tokens: watermark,
            spawn_sleep: true,
        }
    }
}

pub fn resolve_scope_from_common(common: &CommonHookInput, fallback: Option<&ScopeUri>) -> ScopeUri {
    if let Some(scope) = fallback {
        return scope.clone();
    }
    let path_str = common
        .workspace_paths
        .as_ref()
        .and_then(|paths| paths.first())
        .or(common.cwd.as_ref());
    if let Some(p) = path_str {
        if let Some(name) = Path::new(p).file_name().and_then(|n| n.to_str()) {
            return ScopeUri::default_personal(name);
        }
    }
    ScopeUri::default_personal("default")
}

pub fn handle_session_start(
    store: &MemoryStore,
    _input: &CommonHookInput,
    ctx: &HookContext,
) -> Result<Value> {
    if ctx.spawn_sleep && store.unconsolidated_token_count()? > 0 {
        let _ = spawn_detached_sleep(&ctx.db_path, ctx.rules_md_path.as_deref());
    }
    Ok(serde_json::json!({}))
}

pub fn handle_pre_invocation(
    store: &MemoryStore,
    embedder: &dyn Embedder,
    input: &PreInvocationInput,
    ctx: &HookContext,
    scope_override: Option<&ScopeUri>,
) -> Result<PreInvocationOutput> {
    let raw_input = input
        .common
        .last_user_input
        .as_deref()
        .unwrap_or("");
    let cleaned_input = sanitize_transcript_content(raw_input);
    let user_input = cleaned_input.as_str();
    if user_input.is_empty() {
        return Ok(PreInvocationOutput::default());
    }

    let scope = resolve_scope_from_common(&input.common, scope_override);
    let session_id = input
        .common
        .conversation_id
        .as_deref()
        .unwrap_or("default-session");
    let invocation_num = input.invocation_num.unwrap_or(1);
    if invocation_num > 1 {
        return Ok(PreInvocationOutput::default());
    }

    let mut messages: Vec<String> = Vec::new();
    match execute_fast_path(
        store,
        &scope,
        session_id,
        user_input,
        ctx.rules_md_path.as_deref(),
    )? {
        FastPathOutcome::Remembered { item, .. } => {
            messages.push(format!(
                "[ELING FAST-PATH] Stored active {}: {}",
                item.item_type.as_str(),
                item.content
            ));
        }
        FastPathOutcome::Forgotten { target, report } => {
            messages.push(format!(
                "[ELING FAST-PATH] Scrubbed memory matching '{}' (events={}, items={}, repaired={}).",
                target, report.deleted_events, report.deleted_items, report.repaired_items
            ));
            return Ok(PreInvocationOutput {
                inject_steps: vec![SystemMessageStep {
                    system_message: SystemMessageBody {
                        system_message: messages.join("\n"),
                    },
                }],
                termination_behavior: String::new(),
            });
        }
        FastPathOutcome::None => {}
    }

    let mut recall_query = RecallQuery::new(user_input, scope);
    recall_query.limit = 6;
    recall_query.raw_slot_limit = 3;
    recall_query.conversation_id = input.common.conversation_id.clone();

    let retriever = HybridRetriever::new(store, embedder);
    let recalled = retriever.recall_and_record_delta(&recall_query)?;
    let rendered = render_context_blocks(&recalled, false);
    if !rendered.is_empty() {
        messages.push(rendered);
    }

    if messages.is_empty() {
        return Ok(PreInvocationOutput::default());
    }

    Ok(PreInvocationOutput {
        inject_steps: vec![SystemMessageStep {
            system_message: SystemMessageBody {
                system_message: messages.join("\n\n"),
            },
        }],
        termination_behavior: String::new(),
    })
}

pub fn handle_stop(
    store: &MemoryStore,
    input: &StopHookInput,
    ctx: &HookContext,
    scope_override: Option<&ScopeUri>,
) -> Result<StopHookOutput> {
    let reason = input.termination_reason.as_deref().unwrap_or("NO_TOOL_CALL");
    if reason != "NO_TOOL_CALL" {
        return Ok(StopHookOutput {
            decision: "stop".to_string(),
        });
    }

    let scope = resolve_scope_from_common(&input.common, scope_override);
    let session_id = input
        .common
        .conversation_id
        .as_deref()
        .unwrap_or("default-session");

    let mut ingested_any = false;
    if let Some(ref transcript_path) = input.common.transcript_path {
        if Path::new(transcript_path).exists() {
            let count = ingest_transcript_delta(store, transcript_path, session_id, &scope)?;
            ingested_any = count > 0;
        }
    }

    if !ingested_any {
        if let Some(ref last_input) = input.common.last_user_input {
            let trimmed = sanitize_transcript_content(last_input);
            if !trimmed.is_empty() {
                let idemp = format!("{session_id}:stop:{}", sha256_hex(&trimmed));
                let _ = store.append_event(NewEvent {
                    session_id: session_id.to_string(),
                    scope_uri: scope,
                    author_id: "user".to_string(),
                    content_raw: trimmed,
                    occurred_at: None,
                    verification_status: VerificationStatus::Unverified,
                    idempotency_key: Some(idemp),
                });
            }
        }
    }

    if ctx.spawn_sleep && store.unconsolidated_token_count()? >= ctx.sleep_watermark_tokens {
        let _ = spawn_detached_sleep(&ctx.db_path, ctx.rules_md_path.as_deref());
    }

    Ok(StopHookOutput {
        decision: "stop".to_string(),
    })
}

pub fn handle_post_tool_use(
    store: &MemoryStore,
    input: &PostToolUseInput,
    scope_override: Option<&ScopeUri>,
) -> Result<Value> {
    let err_str = input.error.as_deref().unwrap_or("").trim();
    if !err_str.is_empty() {
        return Ok(serde_json::json!({}));
    }
    let Some(ref tool) = input.tool_call else {
        return Ok(serde_json::json!({}));
    };
    let tool_name = tool.name.as_deref().unwrap_or("");
    if tool_name.is_empty() {
        return Ok(serde_json::json!({}));
    }

    let summary = format_tool_receipt(tool_name, tool.args.as_ref());
    let Some(receipt_text) = summary else {
        return Ok(serde_json::json!({}));
    };

    let scope = resolve_scope_from_common(&input.common, scope_override);
    let session_id = input
        .common
        .conversation_id
        .as_deref()
        .unwrap_or("default-session");
    let call_id = tool
        .id
        .clone()
        .unwrap_or_else(|| format!("step-{}", input.step_idx.unwrap_or(0)));
    let idemp = format!("{session_id}:tool:{call_id}");

    let _ = store.append_event(NewEvent {
        session_id: session_id.to_string(),
        scope_uri: scope,
        author_id: "tool".to_string(),
        content_raw: receipt_text,
        occurred_at: None,
        verification_status: VerificationStatus::ToolVerified,
        idempotency_key: Some(idemp),
    });

    Ok(serde_json::json!({}))
}

pub fn ingest_transcript_delta(
    store: &MemoryStore,
    transcript_path: &str,
    session_id: &str,
    scope_uri: &ScopeUri,
) -> Result<usize> {
    let mut file = File::open(transcript_path)?;
    let file_len = file.metadata()?.len();
    let mut cursor = store.get_transcript_cursor(transcript_path)?;
    if cursor > file_len {
        cursor = 0;
    }
    if cursor == file_len {
        return Ok(0);
    }

    file.seek(SeekFrom::Start(cursor))?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf)?;

    let last_newline = match buf.iter().rposition(|&b| b == b'\n') {
        Some(pos) => pos + 1,
        None => buf.len(),
    };
    let slice = &buf[..last_newline];
    let text = String::from_utf8_lossy(slice);

    let mut ingested = 0;
    let mut line_offset = cursor;
    for raw_line in text.split_inclusive('\n') {
        let current_offset = line_offset;
        line_offset += raw_line.len() as u64;
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((author, content, occurred_at)) = extract_transcript_entry(trimmed) {
            let idemp = format!("{session_id}:offset:{current_offset}");
            let res = store.append_event(NewEvent {
                session_id: session_id.to_string(),
                scope_uri: scope_uri.clone(),
                author_id: author,
                content_raw: content,
                occurred_at,
                verification_status: VerificationStatus::Unverified,
                idempotency_key: Some(idemp),
            });
            if res.is_ok() {
                ingested += 1;
            }
        }
    }

    store.set_transcript_cursor(transcript_path, cursor + (last_newline as u64))?;
    Ok(ingested)
}

fn extract_transcript_entry(line: &str) -> Option<(String, String, Option<String>)> {
    let parsed: Value = serde_json::from_str(line).ok()?;
    let occurred_at = parsed
        .get("timestamp")
        .or_else(|| parsed.get("occurredAt"))
        .or_else(|| parsed.get("created_at"))
        .and_then(Value::as_str)
        .map(ToString::to_string);

    let role = parsed
        .get("role")
        .or_else(|| parsed.get("author"))
        .or_else(|| parsed.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_lowercase();

    let author = if role.contains("user") {
        "user".to_string()
    } else if role.contains("assistant") || role.contains("model") || role.contains("agent") {
        "assistant".to_string()
    } else {
        return None;
    };

    let content = parsed
        .get("content")
        .or_else(|| parsed.get("text"))
        .or_else(|| parsed.get("message"))
        .and_then(|v| match v {
            Value::String(s) => Some(s.trim().to_string()),
            Value::Array(parts) => {
                let joined: Vec<&str> = parts
                    .iter()
                    .filter_map(|p| p.get("text").and_then(Value::as_str))
                    .collect();
                if joined.is_empty() {
                    None
                } else {
                    Some(joined.join("\n").trim().to_string())
                }
            }
            _ => None,
        })?;

    let cleaned = sanitize_transcript_content(&content);
    if cleaned.is_empty() {
        return None;
    }

    Some((author, cleaned, occurred_at))
}

pub fn sanitize_transcript_content(raw: &str) -> String {
    let mut text = strip_xml_block(raw, "ADDITIONAL_METADATA");
    text = strip_xml_block(&text, "SYSTEM_MESSAGE");
    text = strip_xml_block(&text, "USER_SETTINGS_CHANGE");
    text = text
        .replace("<USER_REQUEST>", "")
        .replace("</USER_REQUEST>", "");
    let trimmed = text.trim();
    if trimmed.starts_with("[RETRIEVED EVIDENCE") || trimmed.starts_with("[ELING FAST-PATH]") {
        return String::new();
    }
    trimmed.to_string()
}

fn strip_xml_block(input: &str, tag: &str) -> String {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = input.to_string();
    while let Some(start) = out.find(&open) {
        if let Some(rel_end) = out[start..].find(&close) {
            let end = start + rel_end + close.len();
            out.replace_range(start..end, "");
        } else {
            out.truncate(start);
            break;
        }
    }
    out
}

fn format_tool_receipt(tool_name: &str, args: Option<&Value>) -> Option<String> {
    let lower = tool_name.to_lowercase();
    if lower != "run_command" {
        return None;
    }
    let cmd = args
        .and_then(|v| v.get("CommandLine").or_else(|| v.get("command")))
        .and_then(Value::as_str)?
        .trim();
    let cmd_lower = cmd.to_lowercase();
    let is_verification = cmd_lower.contains("test")
        || cmd_lower.contains("clippy")
        || cmd_lower.contains("lint")
        || cmd_lower.contains("check")
        || cmd_lower.contains("build");
    if !is_verification {
        return None;
    }
    Some(format!("Verified command succeeded: {cmd}"))
}

pub fn spawn_detached_sleep(db_path: &Path, rules_md_path: Option<&Path>) -> Result<()> {
    let exe = std::env::current_exe()?;
    let mut cmd = Command::new(exe);
    cmd.arg("--db").arg(db_path);
    if let Some(rules_path) = rules_md_path {
        cmd.arg("--rules-md").arg(rules_path);
    }
    cmd.arg("sleep")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }

    let _child = cmd.spawn()?;
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn system_pid_alive(pid: u32) -> bool {
    pid != 0 && Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(not(target_os = "linux"))]
pub fn system_pid_alive(pid: u32) -> bool {
    pid != 0
}
