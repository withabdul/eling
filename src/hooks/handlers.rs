use serde_json::Value;
use std::path::Path;

use crate::core::config::{load_global_config, resolve_context, ResolvedContext};
use crate::core::domain::{
    sha256_hex, ActorRole, NewEvent, RecallQuery, ScopeUri, VerificationStatus,
};
use crate::core::error::Result;
use crate::core::fast_path::{execute_fast_path_for_author, FastPathOutcome};
use crate::http::decision::{filter_and_rerank_candidates, DecisionClient, DecisionConfig};
use crate::http::embedder::Embedder;
use crate::retrieval::{render_focused_context_blocks, ContextFocusConfig, HybridRetriever};
use crate::sleep::{is_routine_tool_receipt, passes_admission_gate};
use crate::store::MemoryStore;

use super::process::spawn_detached_sleep;
use super::receipts::{
    format_tool_failure_receipt_with_redaction, format_tool_receipt_with_redaction,
};
use super::transcript::{
    append_uploaded_transcript, ingest_transcript_delta_with_author, sanitize_transcript_content,
};
use super::types::{
    CommonHookInput, HookContext, PostToolUseInput, PreInvocationInput, PreInvocationOutput,
    StopHookInput, StopHookOutput, SystemMessageBody, SystemMessageStep,
};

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

pub(crate) fn resolve_hook_context(
    common: &CommonHookInput,
    ctx: &HookContext,
    scope_override: Option<&ScopeUri>,
) -> ResolvedContext {
    if let Some(ref remote) = ctx.remote {
        return remote.resolved.clone();
    }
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
    let rendered =
        render_focused_context_blocks(user_input, &recalled, false, ContextFocusConfig::from_env());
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
    if let Some(ref remote) = ctx.remote {
        ingested_any = append_uploaded_transcript(
            store,
            &remote.transcript,
            session_id,
            &resolved.write_scope,
            &resolved.author_id,
        )? > 0;
    } else if let Some(ref transcript_path) = input.common.transcript_path {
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
                let redacted = store.redact_text(&trimmed);
                let idemp = format!("{session_id}:stop:{}", sha256_hex(&redacted));
                if let Err(err) = store.append_event(NewEvent {
                    session_id: session_id.to_string(),
                    scope_uri: resolved.write_scope,
                    author_id: resolved.author_id,
                    actor_role: ActorRole::User,
                    content_raw: redacted,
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
        let failure_text = format_tool_failure_receipt_with_redaction(
            tool_name,
            tool.args.as_ref(),
            err_str,
            store.redaction_config(),
        );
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

    let summary =
        format_tool_receipt_with_redaction(tool_name, tool.args.as_ref(), store.redaction_config());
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
