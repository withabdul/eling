use serde_json::{json, Value};

use crate::core::domain::{sha256_hex, ActorRole, NewEvent, ScopeUri, VerificationStatus};
use crate::core::error::Result;
use crate::store::MemoryStore;

use super::adapter::{
    first_str, join_injected_messages, normalize_common_input, normalize_post_tool_use,
    parse_stdin_value, HookDispatch, HookEventKind,
};
use super::transcript::sanitize_transcript_content;
use super::{
    handle_post_tool_use, handle_pre_invocation, handle_session_start, handle_stop,
    resolve_hook_context, spawn_detached_sleep, CommonHookInput, PreInvocationInput, StopHookInput,
};

pub(super) fn dispatch_hermes(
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
                Ok(json!({ "context": context }))
            }
        }
        HookEventKind::Stop => handle_hermes_stop(&payload, common, dispatch),
        HookEventKind::PostToolUse => {
            let input = normalize_post_tool_use(&payload, common);
            handle_post_tool_use(dispatch.store, &input, dispatch.scope_override)?;
            Ok(json!({}))
        }
    }
}

fn handle_hermes_stop(
    payload: &Value,
    common: CommonHookInput,
    dispatch: &HookDispatch<'_>,
) -> Result<Value> {
    let force_sleep = payload
        .get("force_sleep")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let turn_index = payload.get("turn_index").and_then(Value::as_u64);
    let resolved = resolve_hook_context(&common, dispatch.ctx, dispatch.scope_override);
    let session_id = common
        .conversation_id
        .as_deref()
        .unwrap_or("hermes-session");

    let mut ingested = 0usize;
    let mut handled_direct = false;

    if let Some(turns) = payload.get("turns").and_then(Value::as_array) {
        handled_direct = true;
        for (idx, item) in turns.iter().enumerate() {
            let item_turn_idx = item
                .get("turn_index")
                .and_then(Value::as_u64)
                .or(Some(idx as u64));
            if let Some(role) = first_str(item, &["role"]) {
                if let Some(content) = first_str(item, &["content", "text"]) {
                    let is_user = role.eq_ignore_ascii_case("user");
                    let is_assistant = role.eq_ignore_ascii_case("assistant");
                    if (is_user || is_assistant)
                        && append_hermes_turn_event(
                            dispatch.store,
                            session_id,
                            &resolved.write_scope,
                            if is_user {
                                &resolved.author_id
                            } else {
                                "assistant"
                            },
                            if is_user {
                                ActorRole::User
                            } else {
                                ActorRole::Assistant
                            },
                            content,
                            item_turn_idx,
                        )?
                    {
                        ingested += 1;
                    }
                }
            }
        }
    }

    let user_text = first_str(payload, &["user_content", "user"]);
    let assistant_text = first_str(payload, &["assistant_content", "assistant"]);
    if user_text.is_some() || assistant_text.is_some() {
        handled_direct = true;
        if let Some(text) = user_text {
            if append_hermes_turn_event(
                dispatch.store,
                session_id,
                &resolved.write_scope,
                &resolved.author_id,
                ActorRole::User,
                text,
                turn_index,
            )? {
                ingested += 1;
            }
        }
        if let Some(text) = assistant_text {
            if append_hermes_turn_event(
                dispatch.store,
                session_id,
                &resolved.write_scope,
                "assistant",
                ActorRole::Assistant,
                text,
                turn_index,
            )? {
                ingested += 1;
            }
        }
    }

    if !handled_direct {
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
    }

    let should_sleep = if force_sleep {
        dispatch.ctx.spawn_sleep && dispatch.store.unconsolidated_token_count()? > 0
    } else {
        handled_direct
            && dispatch.ctx.spawn_sleep
            && dispatch.store.unconsolidated_token_count()? >= dispatch.ctx.sleep_watermark_tokens
    };
    if should_sleep {
        if let Err(err) =
            spawn_detached_sleep(&dispatch.ctx.db_path, dispatch.ctx.rules_md_path.as_deref())
        {
            eprintln!("eling warning: failed to spawn detached sleep worker: {err}");
        }
    }

    Ok(json!({ "ingested": ingested }))
}

fn append_hermes_turn_event(
    store: &MemoryStore,
    session_id: &str,
    scope_uri: &ScopeUri,
    author_id: &str,
    actor_role: ActorRole,
    raw_content: &str,
    turn_index: Option<u64>,
) -> Result<bool> {
    let cleaned = sanitize_transcript_content(raw_content);
    if cleaned.is_empty() {
        return Ok(false);
    }
    let redacted = store.redact_text(&cleaned);
    let role_tag = match actor_role {
        ActorRole::User => "user",
        ActorRole::Assistant => "assistant",
        _ => "other",
    };
    let digest = sha256_hex(&redacted);
    let idemp = match turn_index {
        Some(idx) => format!("{session_id}:hermes:{role_tag}:{idx}:{digest}"),
        None => format!("{session_id}:hermes:{role_tag}:{digest}"),
    };
    store.append_event(NewEvent {
        session_id: session_id.to_string(),
        scope_uri: scope_uri.clone(),
        author_id: author_id.to_string(),
        actor_role,
        content_raw: redacted,
        occurred_at: None,
        verification_status: VerificationStatus::Unverified,
        idempotency_key: Some(idemp),
    })?;
    Ok(true)
}
