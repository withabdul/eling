pub mod adapter;
pub mod process;
pub mod transcript;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

use crate::core::config::{load_global_config, resolve_context, GlobalConfig, ResolvedContext};
use crate::core::domain::{
    sha256_hex, ActorRole, NewEvent, RecallQuery, ScopeUri, VerificationStatus,
};
use crate::core::error::Result;
use crate::core::fast_path::{execute_fast_path_for_author, FastPathOutcome};
use crate::http::decision::{filter_and_rerank_candidates, DecisionClient, DecisionConfig};
use crate::http::embedder::Embedder;
use crate::retrieval::{render_context_blocks, HybridRetriever};
use crate::sleep::{is_routine_tool_receipt, passes_admission_gate};
use crate::store::MemoryStore;

pub use adapter::{dispatch_hook, HookDispatch, HookEventKind, HookHarness};
pub use process::{spawn_detached_sleep, system_pid_alive};
pub use transcript::{
    ingest_transcript_delta, ingest_transcript_delta_with_author, sanitize_transcript_content,
};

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
    pub default_space: Option<String>,
    pub default_author: Option<String>,
    pub decision_filter: bool,
    pub global_config: GlobalConfig,
}

impl HookContext {
    pub fn new(db_path: PathBuf, rules_md_path: Option<PathBuf>) -> Self {
        let watermark = std::env::var("ELING_SLEEP_WATERMARK_TOKENS")
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(DEFAULT_WATERMARK_TOKENS);
        let decision_filter = DecisionConfig::from_env().pre_invocation_filter;
        Self {
            db_path,
            rules_md_path,
            sleep_watermark_tokens: watermark,
            spawn_sleep: true,
            default_space: None,
            default_author: None,
            decision_filter,
            global_config: load_global_config(None),
        }
    }
}

fn workspace_path_from_common(common: &CommonHookInput) -> Option<&Path> {
    common
        .workspace_paths
        .as_ref()
        .and_then(|paths| paths.first())
        .or(common.cwd.as_ref())
        .map(Path::new)
}

pub fn resolve_scope_from_common(
    common: &CommonHookInput,
    fallback: Option<&ScopeUri>,
) -> ScopeUri {
    let global = load_global_config(None);
    resolve_context(
        workspace_path_from_common(common),
        fallback,
        None,
        None,
        &global,
    )
    .write_scope
}

fn resolve_hook_context(
    common: &CommonHookInput,
    ctx: &HookContext,
    scope_override: Option<&ScopeUri>,
) -> ResolvedContext {
    resolve_context(
        workspace_path_from_common(common),
        scope_override,
        ctx.default_space.as_deref(),
        ctx.default_author.as_deref(),
        &ctx.global_config,
    )
}

pub fn handle_session_start(
    store: &MemoryStore,
    _input: &CommonHookInput,
    ctx: &HookContext,
) -> Result<Value> {
    if ctx.spawn_sleep && store.unconsolidated_token_count()? > 0 {
        if let Err(err) = spawn_detached_sleep(&ctx.db_path, ctx.rules_md_path.as_deref()) {
            eprintln!("eling warning: failed to spawn detached sleep worker: {err}");
        }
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
    handle_pre_invocation_with_decision(store, embedder, None, input, ctx, scope_override)
}

pub fn handle_pre_invocation_with_decision(
    store: &MemoryStore,
    embedder: &dyn Embedder,
    decision: Option<&dyn DecisionClient>,
    input: &PreInvocationInput,
    ctx: &HookContext,
    scope_override: Option<&ScopeUri>,
) -> Result<PreInvocationOutput> {
    let raw_input = input.common.last_user_input.as_deref().unwrap_or("");
    let cleaned_input = sanitize_transcript_content(raw_input);
    let user_input = cleaned_input.as_str();
    if user_input.is_empty() {
        return Ok(PreInvocationOutput::default());
    }

    let resolved = resolve_hook_context(&input.common, ctx, scope_override);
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
    match execute_fast_path_for_author(
        store,
        &resolved.write_scope,
        session_id,
        &resolved.author_id,
        user_input,
        ctx.rules_md_path.as_deref(),
    )? {
        FastPathOutcome::Remembered {
            item,
            contested_with_id,
            ..
        } => {
            if let Some(conflict_id) = contested_with_id {
                messages.push(format!(
                    "[ELING FAST-PATH] Stored CONTESTED {} (conflicts with {}): {}",
                    item.item_type.as_str(),
                    conflict_id,
                    item.content
                ));
            } else {
                messages.push(format!(
                    "[ELING FAST-PATH] Stored active {}: {}",
                    item.item_type.as_str(),
                    item.content
                ));
            }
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

    let mut recall_query = RecallQuery::new(user_input, resolved.write_scope);
    recall_query.read_scopes = resolved.read_scopes;
    recall_query.limit = 6;
    recall_query.raw_slot_limit = 3;
    recall_query.conversation_id = input.common.conversation_id.clone();

    let retriever = HybridRetriever::new(store, embedder);
    let mut recalled = retriever.recall_and_record_delta(&recall_query)?;
    recalled
        .raw_evidence
        .retain(|c| !is_routine_tool_receipt(&c.content) && passes_admission_gate(&c.content));
    recalled.distilled_notes.retain(|c| {
        !is_routine_tool_receipt(&c.content)
            && (c.verification_status.is_verified() || passes_admission_gate(&c.content))
    });
    if ctx.decision_filter {
        let owned_client;
        let client: &dyn DecisionClient = match decision {
            Some(c) => c,
            None => {
                owned_client = DecisionConfig::from_env().build();
                owned_client.as_ref()
            }
        };
        if !client.is_heuristic() {
            filter_and_rerank_candidates(client, user_input, &mut recalled.raw_evidence);
            filter_and_rerank_candidates(client, user_input, &mut recalled.distilled_notes);
        }
    }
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
    let reason = input
        .termination_reason
        .as_deref()
        .unwrap_or("NO_TOOL_CALL");
    if reason != "NO_TOOL_CALL" {
        return Ok(StopHookOutput {
            decision: "stop".to_string(),
        });
    }

    let resolved = resolve_hook_context(&input.common, ctx, scope_override);
    let session_id = input
        .common
        .conversation_id
        .as_deref()
        .unwrap_or("default-session");

    let mut ingested_any = false;
    if let Some(ref transcript_path) = input.common.transcript_path {
        if Path::new(transcript_path).exists() {
            let count = ingest_transcript_delta_with_author(
                store,
                transcript_path,
                session_id,
                &resolved.write_scope,
                &resolved.author_id,
            )?;
            ingested_any = count > 0;
        }
    }

    if !ingested_any {
        if let Some(ref last_input) = input.common.last_user_input {
            let trimmed = sanitize_transcript_content(last_input);
            if !trimmed.is_empty() {
                let idemp = format!("{session_id}:stop:{}", sha256_hex(&trimmed));
                if let Err(err) = store.append_event(NewEvent {
                    session_id: session_id.to_string(),
                    scope_uri: resolved.write_scope,
                    author_id: resolved.author_id,
                    actor_role: ActorRole::User,
                    content_raw: trimmed,
                    occurred_at: None,
                    verification_status: VerificationStatus::Unverified,
                    idempotency_key: Some(idemp),
                }) {
                    eprintln!("eling warning: failed to append stop fallback event: {err}");
                }
            }
        }
    }

    if ctx.spawn_sleep && store.unconsolidated_token_count()? >= ctx.sleep_watermark_tokens {
        if let Err(err) = spawn_detached_sleep(&ctx.db_path, ctx.rules_md_path.as_deref()) {
            eprintln!("eling warning: failed to spawn detached sleep worker: {err}");
        }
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
    let Some(ref tool) = input.tool_call else {
        return Ok(serde_json::json!({}));
    };
    let tool_name = tool.name.as_deref().unwrap_or("");
    if tool_name.is_empty() {
        return Ok(serde_json::json!({}));
    }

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

    let err_str = input.error.as_deref().unwrap_or("").trim();
    if !err_str.is_empty() {
        let failure_text = format_tool_failure_receipt(tool_name, tool.args.as_ref(), err_str);
        let idemp = format!("{session_id}:tool_err:{call_id}");
        if let Err(err) = store.append_event(NewEvent {
            session_id: session_id.to_string(),
            scope_uri: scope,
            author_id: "tool_error".to_string(),
            actor_role: ActorRole::ToolError,
            content_raw: failure_text,
            occurred_at: None,
            verification_status: VerificationStatus::ToolVerified,
            idempotency_key: Some(idemp),
        }) {
            eprintln!("eling warning: failed to append tool error event: {err}");
        }
        return Ok(serde_json::json!({}));
    }

    let summary = format_tool_receipt(tool_name, tool.args.as_ref());
    let Some(receipt_text) = summary else {
        return Ok(serde_json::json!({}));
    };
    let idemp = format!("{session_id}:tool:{call_id}");

    if let Err(err) = store.append_event(NewEvent {
        session_id: session_id.to_string(),
        scope_uri: scope,
        author_id: "tool".to_string(),
        actor_role: ActorRole::Tool,
        content_raw: receipt_text,
        occurred_at: None,
        verification_status: VerificationStatus::ToolVerified,
        idempotency_key: Some(idemp),
    }) {
        eprintln!("eling warning: failed to append tool receipt event: {err}");
    }

    Ok(serde_json::json!({}))
}

fn format_tool_failure_receipt(tool_name: &str, args: Option<&Value>, err_str: &str) -> String {
    let target = args
        .and_then(|v| {
            v.get("CommandLine")
                .or_else(|| v.get("command"))
                .or_else(|| v.get("cmd"))
                .or_else(|| v.get("Path"))
                .or_else(|| v.get("path"))
        })
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.replace(['\r', '\n'], " ")
                .chars()
                .take(160)
                .collect::<String>()
        });
    let clean_err: String = err_str
        .replace(['\r', '\n'], " ")
        .chars()
        .take(160)
        .collect();
    match target {
        Some(t) => format!("Tool failure ({tool_name}): {t} | error: {clean_err}"),
        None => format!("Tool failure ({tool_name}): error: {clean_err}"),
    }
}

fn is_shell_tool_name(tool_name: &str) -> bool {
    matches!(
        tool_name.to_lowercase().as_str(),
        "run_command"
            | "bash"
            | "shell"
            | "shell_command"
            | "exec_command"
            | "execute_command"
            | "terminal"
    )
}

fn format_tool_receipt(tool_name: &str, args: Option<&Value>) -> Option<String> {
    if !is_shell_tool_name(tool_name) {
        return None;
    }
    let cmd = args
        .and_then(|v| {
            v.get("CommandLine")
                .or_else(|| v.get("command"))
                .or_else(|| v.get("cmd"))
                .or_else(|| v.get("script"))
        })
        .and_then(Value::as_str)?
        .trim();
    if cmd.is_empty() || cmd.lines().count() > 4 {
        return None;
    }
    if !command_has_verification_verb(cmd) {
        return None;
    }
    let compact: String = cmd.replace(['\r', '\n'], " ").chars().take(240).collect();
    Some(format!("Verified command succeeded: {compact}"))
}

fn command_has_verification_verb(cmd: &str) -> bool {
    split_shell_segments(cmd)
        .into_iter()
        .any(segment_is_verification_command)
}

fn split_shell_segments(cmd: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut start = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let bytes = cmd.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\'' && !in_double {
            in_single = !in_single;
            i += 1;
            continue;
        }
        if b == b'"' && !in_single {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if !in_single && !in_double {
            let is_double_sep = i + 1 < bytes.len()
                && ((b == b'&' && bytes[i + 1] == b'&') || (b == b'|' && bytes[i + 1] == b'|'));
            let is_single_sep = matches!(b, b';' | b'|' | b'\n' | b'\r');
            if is_double_sep || is_single_sep {
                let seg = cmd[start..i].trim();
                if !seg.is_empty() {
                    segments.push(seg);
                }
                i += if is_double_sep { 2 } else { 1 };
                start = i;
                continue;
            }
        }
        i += 1;
    }
    let tail = cmd[start..].trim();
    if !tail.is_empty() {
        segments.push(tail);
    }
    segments
}

fn segment_is_verification_command(segment: &str) -> bool {
    let tokens: Vec<&str> = segment.split_whitespace().collect();
    if tokens.is_empty() {
        return false;
    }
    let mut idx = 0usize;
    while idx < tokens.len() {
        let tok = tokens[idx];
        if tok.starts_with("$env:") {
            return false;
        }
        if tok.contains('=') && !tok.starts_with('-') {
            idx += 1;
            continue;
        }
        let norm = normalize_exe_name(tok);
        if matches!(
            norm.as_str(),
            "rtk" | "npx" | "bunx" | "uv" | "env" | "sudo" | "time" | "exec"
        ) {
            idx += 1;
            continue;
        }
        break;
    }
    let Some(raw_exe) = tokens.get(idx) else {
        return false;
    };
    let exe = normalize_exe_name(raw_exe);
    let rest = &tokens[idx + 1..];
    let arg1 = rest.first().map(|s| s.to_lowercase());
    let arg2 = rest.get(1).map(|s| s.to_lowercase());

    if matches!(
        exe.as_str(),
        "pytest"
            | "jest"
            | "vitest"
            | "tsc"
            | "eslint"
            | "ruff"
            | "mypy"
            | "clippy-driver"
            | "cargo-clippy"
    ) {
        return true;
    }
    if exe == "rustfmt" {
        return rest.contains(&"--check");
    }
    if exe == "cargo" {
        return matches!(arg1.as_deref(), Some("test" | "clippy" | "check" | "build"))
            || (arg1.as_deref() == Some("fmt") && rest.contains(&"--check"));
    }
    if matches!(exe.as_str(), "bun" | "npm" | "pnpm" | "yarn") {
        let sub = if arg1.as_deref() == Some("run") {
            arg2.as_deref()
        } else {
            arg1.as_deref()
        };
        return matches!(
            sub,
            Some("test" | "tests" | "build" | "lint" | "typecheck" | "check")
        );
    }
    if exe == "go" {
        return matches!(arg1.as_deref(), Some("test" | "build" | "vet"));
    }
    if matches!(exe.as_str(), "python" | "python3") {
        return arg1.as_deref() == Some("-m")
            && matches!(
                arg2.as_deref(),
                Some("pytest" | "unittest" | "mypy" | "ruff")
            );
    }
    false
}

fn normalize_exe_name(token: &str) -> String {
    let trimmed = token.trim_matches(|c| c == '"' || c == '\'');
    let base = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed)
        .to_lowercase();
    base.strip_suffix(".exe")
        .or_else(|| base.strip_suffix(".cmd"))
        .or_else(|| base.strip_suffix(".bat"))
        .unwrap_or(&base)
        .to_string()
}
