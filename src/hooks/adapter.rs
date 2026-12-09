use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::core::domain::ScopeUri;
use crate::core::error::Result;
use crate::core::fast_path::execute_fast_path_for_author;
use crate::http::embedder::Embedder;
use crate::store::MemoryStore;

use super::transcript::sanitize_transcript_content;
use super::{
    handle_post_tool_use, handle_pre_invocation, handle_session_start, handle_stop,
    resolve_hook_context, CommonHookInput, HookContext, PostToolUseInput, PreInvocationInput,
    StopHookInput, ToolCallPayload,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookHarness {
    Antigravity,
    Codex,
    Cursor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookEventKind {
    SessionStart,
    PreInvocation,
    Stop,
    PostToolUse,
}

pub struct HookDispatch<'a> {
    pub store: &'a MemoryStore,
    pub embedder: &'a dyn Embedder,
    pub ctx: &'a HookContext,
    pub scope_override: Option<&'a ScopeUri>,
}

pub fn dispatch_hook(
    harness: HookHarness,
    event: HookEventKind,
    raw_stdin: &str,
    dispatch: &HookDispatch<'_>,
) -> Result<Value> {
    match harness {
        HookHarness::Antigravity => dispatch_antigravity(event, raw_stdin, dispatch),
        HookHarness::Codex => dispatch_codex(event, raw_stdin, dispatch),
        HookHarness::Cursor => dispatch_cursor(event, raw_stdin, dispatch),
    }
}

fn dispatch_antigravity(
    event: HookEventKind,
    raw_stdin: &str,
    dispatch: &HookDispatch<'_>,
) -> Result<Value> {
    match event {
        HookEventKind::SessionStart => {
            let input: CommonHookInput = parse_stdin_json(raw_stdin);
            handle_session_start(dispatch.store, &input, dispatch.ctx)
        }
        HookEventKind::PreInvocation => {
            let input: PreInvocationInput = parse_stdin_json(raw_stdin);
            let out = handle_pre_invocation(
                dispatch.store,
                dispatch.embedder,
                &input,
                dispatch.ctx,
                dispatch.scope_override,
            )?;
            Ok(serde_json::to_value(out)?)
        }
        HookEventKind::Stop => {
            let input: StopHookInput = parse_stdin_json(raw_stdin);
            let out = handle_stop(
                dispatch.store,
                &input,
                dispatch.ctx,
                dispatch.scope_override,
            )?;
            Ok(serde_json::to_value(out)?)
        }
        HookEventKind::PostToolUse => {
            let input: PostToolUseInput = parse_stdin_json(raw_stdin);
            handle_post_tool_use(dispatch.store, &input, dispatch.scope_override)
        }
    }
}

fn dispatch_codex(
    event: HookEventKind,
    raw_stdin: &str,
    dispatch: &HookDispatch<'_>,
) -> Result<Value> {
    let payload = parse_stdin_value(raw_stdin);
    let common = normalize_common_input(&payload);

    match event {
        HookEventKind::SessionStart => {
            handle_session_start(dispatch.store, &common, dispatch.ctx)?;
            Ok(json!({}))
        }
        HookEventKind::PreInvocation => {
            let input = PreInvocationInput {
                common,
                invocation_num: Some(1),
                initial_num_steps: Some(1),
            };
            let out = handle_pre_invocation(
                dispatch.store,
                dispatch.embedder,
                &input,
                dispatch.ctx,
                dispatch.scope_override,
            )?;
            let context = join_injected_messages(&out.inject_steps);
            if context.is_empty() {
                Ok(json!({}))
            } else {
                Ok(json!({
                    "hookSpecificOutput": {
                        "hookEventName": "UserPromptSubmit",
                        "additionalContext": context
                    }
                }))
            }
        }
        HookEventKind::Stop => {
            let input = StopHookInput {
                common,
                termination_reason: Some("NO_TOOL_CALL".to_string()),
                ..StopHookInput::default()
            };
            let _ = handle_stop(
                dispatch.store,
                &input,
                dispatch.ctx,
                dispatch.scope_override,
            )?;
            Ok(json!({}))
        }
        HookEventKind::PostToolUse => {
            let input = normalize_post_tool_use(&payload, common);
            handle_post_tool_use(dispatch.store, &input, dispatch.scope_override)?;
            Ok(json!({}))
        }
    }
}

fn dispatch_cursor(
    event: HookEventKind,
    raw_stdin: &str,
    dispatch: &HookDispatch<'_>,
) -> Result<Value> {
    let payload = parse_stdin_value(raw_stdin);
    let common = normalize_common_input(&payload);

    match event {
        HookEventKind::SessionStart => {
            handle_session_start(dispatch.store, &common, dispatch.ctx)?;
            Ok(json!({}))
        }
        HookEventKind::PreInvocation => {
            let raw_input = common.last_user_input.as_deref().unwrap_or("");
            let cleaned_input = sanitize_transcript_content(raw_input);
            if !cleaned_input.is_empty() {
                let resolved = resolve_hook_context(&common, dispatch.ctx, dispatch.scope_override);
                let session_id = common
                    .conversation_id
                    .as_deref()
                    .unwrap_or("default-session");
                let _ = execute_fast_path_for_author(
                    dispatch.store,
                    &resolved.write_scope,
                    session_id,
                    &resolved.author_id,
                    &cleaned_input,
                    dispatch.ctx.rules_md_path.as_deref(),
                )?;
            }
            Ok(json!({ "continue": true }))
        }
        HookEventKind::Stop => {
            let status = first_str(&payload, &["status"]).unwrap_or("completed");
            let reason = if status.eq_ignore_ascii_case("completed") {
                "NO_TOOL_CALL"
            } else {
                status
            };
            let input = StopHookInput {
                common,
                termination_reason: Some(reason.to_string()),
                ..StopHookInput::default()
            };
            let _ = handle_stop(
                dispatch.store,
                &input,
                dispatch.ctx,
                dispatch.scope_override,
            )?;
            Ok(json!({}))
        }
        HookEventKind::PostToolUse => {
            let input = normalize_post_tool_use(&payload, common);
            handle_post_tool_use(dispatch.store, &input, dispatch.scope_override)?;
            Ok(json!({}))
        }
    }
}

fn parse_stdin_json<T: DeserializeOwned + Default>(raw: &str) -> T {
    match serde_json::from_str(raw) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("eling warning: invalid hook JSON payload ({err}), using defaults");
            T::default()
        }
    }
}

fn parse_stdin_value(raw: &str) -> Value {
    match serde_json::from_str::<Value>(raw) {
        Ok(val) => val,
        Err(err) => {
            eprintln!("eling warning: invalid hook JSON payload ({err}), using defaults");
            json!({})
        }
    }
}

fn normalize_common_input(payload: &Value) -> CommonHookInput {
    let conversation_id = first_str(
        payload,
        &[
            "conversation_id",
            "conversationId",
            "session_id",
            "sessionId",
            "generation_id",
        ],
    )
    .map(ToString::to_string);

    let workspace_paths = extract_string_array(
        payload,
        &["workspacePaths", "workspace_paths", "workspace_roots"],
    );

    let cwd = first_str(payload, &["cwd", "working_directory", "workingDirectory"])
        .map(ToString::to_string);

    let transcript_path =
        first_str(payload, &["transcriptPath", "transcript_path"]).map(ToString::to_string);

    let last_user_input = first_str(
        payload,
        &[
            "lastUserInput",
            "last_user_input",
            "prompt",
            "user_prompt",
            "input",
        ],
    )
    .map(ToString::to_string);

    let hook_event_name =
        first_str(payload, &["hookEventName", "hook_event_name"]).map(ToString::to_string);

    CommonHookInput {
        conversation_id,
        workspace_paths,
        transcript_path,
        artifact_directory_path: None,
        model_name: first_str(payload, &["modelName", "model"]).map(ToString::to_string),
        last_user_input,
        hook_event_name,
        cwd,
    }
}

fn normalize_post_tool_use(payload: &Value, common: CommonHookInput) -> PostToolUseInput {
    let tool_name = payload
        .get("toolCall")
        .and_then(|t| t.get("name"))
        .and_then(Value::as_str)
        .or_else(|| first_str(payload, &["tool_name", "toolName"]))
        .map(ToString::to_string)
        .or_else(|| {
            if first_str(payload, &["command", "cmd"]).is_some() {
                Some("shell".to_string())
            } else {
                None
            }
        });

    let tool_id = payload
        .get("toolCall")
        .and_then(|t| t.get("id"))
        .and_then(Value::as_str)
        .or_else(|| first_str(payload, &["tool_use_id", "toolUseId", "call_id", "callId"]))
        .map(ToString::to_string);

    let tool_args = payload
        .get("toolCall")
        .and_then(|t| t.get("args"))
        .cloned()
        .or_else(|| payload.get("tool_input").cloned())
        .or_else(|| payload.get("toolInput").cloned())
        .or_else(|| first_str(payload, &["command", "cmd"]).map(|cmd| json!({ "command": cmd })));

    let error = extract_tool_error(payload);

    let tool_call = tool_name.map(|name| ToolCallPayload {
        id: tool_id,
        name: Some(name),
        args: tool_args,
    });

    PostToolUseInput {
        common,
        tool_call,
        step_idx: payload
            .get("stepIdx")
            .or_else(|| payload.get("step_idx"))
            .and_then(Value::as_u64),
        error,
    }
}

fn extract_tool_error(payload: &Value) -> Option<String> {
    if let Some(err) = first_str(payload, &["error", "error_message", "stderr"]) {
        if !err.trim().is_empty() {
            return Some(err.trim().to_string());
        }
    }
    if let Some(resp) = payload
        .get("tool_response")
        .or_else(|| payload.get("result"))
    {
        if let Some(err) = first_str(resp, &["error", "stderr"]) {
            if !err.trim().is_empty() {
                return Some(err.trim().to_string());
            }
        }
        if let Some(code) = resp
            .get("exit_code")
            .or_else(|| resp.get("exitCode"))
            .and_then(Value::as_i64)
        {
            if code != 0 {
                let output = first_str(resp, &["output", "stdout"]).unwrap_or("");
                let summary = if output.trim().is_empty() {
                    format!("command exited with status {code}")
                } else {
                    format!("exit {code}: {}", output.trim())
                };
                return Some(summary);
            }
        }
    }
    if let Some(code) = payload
        .get("exit_code")
        .or_else(|| payload.get("exitCode"))
        .and_then(Value::as_i64)
    {
        if code != 0 {
            let output = first_str(payload, &["output", "stdout"]).unwrap_or("");
            let summary = if output.trim().is_empty() {
                format!("command exited with status {code}")
            } else {
                format!("exit {code}: {}", output.trim())
            };
            return Some(summary);
        }
    }
    None
}

fn join_injected_messages(steps: &[super::SystemMessageStep]) -> String {
    steps
        .iter()
        .map(|s| s.system_message.system_message.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn first_str<'a>(val: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        if let Some(s) = val.get(*key).and_then(Value::as_str) {
            if !s.trim().is_empty() {
                return Some(s);
            }
        }
    }
    None
}

fn extract_string_array(val: &Value, keys: &[&str]) -> Option<Vec<String>> {
    for key in keys {
        if let Some(arr) = val.get(*key).and_then(Value::as_array) {
            let items: Vec<String> = arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect();
            if !items.is_empty() {
                return Some(items);
            }
        }
    }
    None
}
