mod normalize;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::core::domain::ScopeUri;
use crate::core::error::Result;
use crate::core::fast_path::execute_fast_path_for_author;
use crate::http::embedder::Embedder;
use crate::retrieval::render_standing_rules_markdown;
use crate::store::MemoryStore;

use super::hermes::dispatch_hermes;
use super::transcript::sanitize_transcript_content;
use super::{
    handle_post_tool_use, handle_pre_invocation, handle_session_start, handle_stop,
    resolve_hook_context, CommonHookInput, HookContext, PostToolUseInput, PreInvocationInput,
    StopHookInput,
};

pub(super) use normalize::{first_str, join_injected_messages, normalize_post_tool_use};
pub(crate) use normalize::{normalize_common_input, parse_stdin_value};

const MAX_SESSION_RULES: usize = 150;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HookHarness {
    Antigravity,
    Codex,
    Cursor,
    Hermes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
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
        HookHarness::Hermes => dispatch_hermes(event, raw_stdin, dispatch),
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
            let mut input: PreInvocationInput = parse_stdin_json(raw_stdin);
            input.invocation_num = input.invocation_num.map(|index| index.saturating_add(1));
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
        HookEventKind::Stop if payload.get("turns").is_some_and(Value::is_array) => {
            dispatch_hermes(event, raw_stdin, dispatch)?;
            Ok(json!({}))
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

fn cursor_session_context(common: &CommonHookInput, dispatch: &HookDispatch<'_>) -> Result<Value> {
    let resolved = resolve_hook_context(common, dispatch.ctx, dispatch.scope_override);
    let rules = dispatch
        .store
        .list_active_standing_rules_multi(&resolved.read_scopes, MAX_SESSION_RULES)?;
    if rules.is_empty() {
        return Ok(json!({}));
    }
    Ok(json!({ "additional_context": render_standing_rules_markdown(&rules) }))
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
            cursor_session_context(&common, dispatch)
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
