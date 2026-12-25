use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::Arc;

use crate::core::domain::{ActorRole, NewEvent, RecallQuery, ScopeUri, VerificationStatus};
use crate::core::error::{ElingError, Result};
use crate::core::fast_path::{store_remembered_item, RememberRequest};
use crate::hooks::{dispatch_hook, HookContext, HookDispatch, HookEventKind, RemoteHookInput};
use crate::retrieval::render::render_standing_rules_markdown;
use crate::retrieval::{render_focused_context_blocks, ContextFocusConfig, HybridRetriever};
use crate::sleep::ConsolidatorConfig;
use crate::store::MemoryStore;

use super::api::{
    ForgetRequest, GrepRequest, HealthResponse, HookRequest, HookResponse, IngestRequest,
    ProviderStatus, RecallRequest, RememberApiRequest, RulesResponse, ScopeRequest, SleepRequest,
    StatusResponse, TimelineRequest, MAX_RESULT_LIMIT,
};
use super::state::ServerState;

const MAX_RULES: usize = 150;

#[derive(Debug)]
pub(super) struct ApiResponse {
    pub(super) status: u16,
    pub(super) body: Value,
}

#[derive(Debug)]
pub(super) struct ApiError {
    status: u16,
    message: String,
}

impl ApiError {
    pub(super) fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    pub(super) fn bad_request(message: impl Into<String>) -> Self {
        Self::new(400, message)
    }

    pub(super) fn payload_too_large() -> Self {
        Self::new(413, "request body is too large")
    }

    pub(super) fn internal() -> Self {
        Self::new(500, "internal server error")
    }

    pub(super) fn into_response(self) -> ApiResponse {
        ApiResponse {
            status: self.status,
            body: json!({ "error": self.message }),
        }
    }
}

impl From<ElingError> for ApiError {
    fn from(err: ElingError) -> Self {
        match err {
            ElingError::InvalidInput(_) | ElingError::InvalidScope(_) => {
                Self::bad_request(err.to_string())
            }
            other => {
                eprintln!("eling error: request failed: {other}");
                Self::internal()
            }
        }
    }
}

pub(super) fn handle_request<F>(
    state: &Arc<ServerState>,
    method: &str,
    path: &str,
    authorization: Option<&str>,
    read_body: F,
) -> ApiResponse
where
    F: FnOnce() -> std::result::Result<Vec<u8>, ApiError>,
{
    route(state, method, path, authorization, read_body).unwrap_or_else(ApiError::into_response)
}

fn route<F>(
    state: &Arc<ServerState>,
    method: &str,
    path: &str,
    authorization: Option<&str>,
    read_body: F,
) -> std::result::Result<ApiResponse, ApiError>
where
    F: FnOnce() -> std::result::Result<Vec<u8>, ApiError>,
{
    if path == "/health" {
        require_method(method, &["GET", "HEAD"])?;
        return respond(&HealthResponse {
            status: "ok".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        });
    }
    if !state.is_authorized(authorization) {
        return Err(ApiError::new(401, "missing or invalid bearer token"));
    }
    if path == "/v1/status" && method == "GET" {
        return respond(&status(state, &ScopeRequest::default())?);
    }

    let handler: fn(&Arc<ServerState>, &[u8]) -> std::result::Result<ApiResponse, ApiError> =
        match path {
            "/v1/ingest" => |state, body| respond(&ingest(state, parse(body)?)?),
            "/v1/remember" => |state, body| respond(&remember(state, parse(body)?)?),
            "/v1/recall" => |state, body| respond(&recall(state, parse(body)?)?),
            "/v1/grep" => |state, body| respond(&grep(state, parse(body)?)?),
            "/v1/forget" => |state, body| respond(&forget(state, parse(body)?)?),
            "/v1/timeline" => |state, body| respond(&timeline(state, parse(body)?)?),
            "/v1/status" => |state, body| respond(&status(state, &parse(body)?)?),
            "/v1/sleep" => |state, body| respond(&sleep(state, parse(body)?)?),
            "/v1/rules" => |state, body| respond(&rules(state, parse(body)?)?),
            "/v1/hook" => |state, body| respond(&hook(state, parse(body)?)?),
            _ => return Err(ApiError::new(404, "unknown endpoint")),
        };
    require_method(method, &["POST"])?;
    let body = read_body()?;
    handler(state, &body)
}

fn require_method(method: &str, allowed: &[&str]) -> std::result::Result<(), ApiError> {
    if allowed.contains(&method) {
        Ok(())
    } else {
        Err(ApiError::new(405, "method not allowed"))
    }
}

fn parse<T: DeserializeOwned>(body: &[u8]) -> std::result::Result<T, ApiError> {
    let raw: &[u8] = if body.iter().all(u8::is_ascii_whitespace) {
        b"{}"
    } else {
        body
    };
    serde_json::from_slice(raw)
        .map_err(|err| ApiError::bad_request(format!("invalid request body: {err}")))
}

fn respond<T: Serialize>(value: &T) -> std::result::Result<ApiResponse, ApiError> {
    let body = serde_json::to_value(value).map_err(|_| ApiError::internal())?;
    Ok(ApiResponse { status: 200, body })
}

fn ingest(state: &ServerState, request: IngestRequest) -> Result<impl Serialize> {
    let resolved = request.scope.resolve_for_write()?;
    let actor_role = match request.role.as_deref() {
        Some(raw) => ActorRole::parse(raw),
        None => ActorRole::from_legacy_author(&resolved.author_id),
    };
    let verification_status = if request.verified {
        VerificationStatus::UserConfirmed
    } else {
        VerificationStatus::Unverified
    };
    state.open_store()?.append_event(NewEvent {
        session_id: request.session,
        scope_uri: resolved.write_scope,
        author_id: resolved.author_id,
        actor_role,
        content_raw: request.text,
        occurred_at: request.occurred_at,
        verification_status,
        idempotency_key: None,
    })
}

fn remember(state: &ServerState, request: RememberApiRequest) -> Result<impl Serialize> {
    let resolved = request.scope.resolve_for_write()?;
    let content = require_text(&request.content, "content")?;
    store_remembered_item(
        &state.open_store()?,
        RememberRequest {
            scope_uri: &resolved.write_scope,
            session_id: &request.session,
            author_id: &resolved.author_id,
            raw_content: content,
            item_content: content.to_string(),
            item_type: request.item_type,
        },
        None,
    )
}

fn recall(state: &ServerState, request: RecallRequest) -> Result<Value> {
    let resolved = request.scope.resolve()?;
    let limit = clamp_limit(request.limit);
    let mut query = RecallQuery::new(require_text(&request.query, "query")?, resolved.write_scope);
    query.read_scopes = resolved.read_scopes;
    query.author_filter = request.author_filter;
    query.as_of = request.as_of;
    query.limit = limit;
    query.raw_slot_limit = limit.div_ceil(2);
    query.recent_turns_limit = clamp_limit(request.recent);
    let store = state.open_store()?;
    let result = HybridRetriever::new(&store, state.embedder.as_ref()).recall(&query)?;
    let context = request.render.then(|| {
        render_focused_context_blocks(&query.text, &result, true, ContextFocusConfig::from_env())
    });
    let mut body = serde_json::to_value(&result)?;
    if let Some(context) = context {
        body["context"] = Value::String(context);
    }
    Ok(body)
}

fn grep(state: &ServerState, request: GrepRequest) -> Result<impl Serialize> {
    let resolved = request.scope.resolve()?;
    state.open_store()?.grep_literal_multi(
        require_text(&request.pattern, "pattern")?,
        &resolved.read_scopes,
        request.case_sensitive,
        clamp_limit(request.limit),
    )
}

fn forget(state: &ServerState, request: ForgetRequest) -> Result<impl Serialize> {
    let resolved = request.scope.resolve_for_write()?;
    state.open_store()?.forget_matching(
        require_text(&request.query, "query")?,
        &resolved.write_scope,
    )
}

fn timeline(state: &ServerState, request: TimelineRequest) -> Result<impl Serialize> {
    let resolved = request.scope.resolve()?;
    state.open_store()?.timeline_multi(
        &resolved.read_scopes,
        request.author_filter.as_deref(),
        request.since.as_deref(),
        request.until.as_deref(),
        clamp_limit(request.limit),
    )
}

fn status(state: &ServerState, request: &ScopeRequest) -> Result<StatusResponse> {
    let resolved = request.scope.resolve()?;
    let store = state.open_store()?;
    Ok(StatusResponse {
        version: env!("CARGO_PKG_VERSION").to_string(),
        db_path: state.db_path.clone(),
        db_size_bytes: std::fs::metadata(&state.db_path).map_or(0, |meta| meta.len()),
        providers: ProviderStatus::from_env(),
        active_scopes: store.store_stats(Some(&resolved.read_scopes))?,
        database: store.store_stats(None)?,
    })
}

fn sleep(state: &ServerState, request: SleepRequest) -> Result<impl Serialize> {
    let resolved = request.scope.resolve_for_write()?;
    let mut config = ConsolidatorConfig::new(resolved.write_scope, None);
    config.batch_limit = clamp_limit(request.batch_limit);
    config.reembed = request.reembed;
    config.semantic_dedup |= request.semantic_dedup;
    config.llm_fold |= request.llm_fold;
    state.run_sleep(config)
}

fn rules(state: &ServerState, request: ScopeRequest) -> Result<RulesResponse> {
    let resolved = request.scope.resolve()?;
    Ok(RulesResponse {
        markdown: rules_markdown(&state.open_store()?, &resolved.read_scopes)?,
    })
}

fn hook(state: &Arc<ServerState>, request: HookRequest) -> Result<HookResponse> {
    let resolved = request.scope.resolve_for_write()?;
    let write_scope = resolved.write_scope.clone();
    let read_scopes = resolved.read_scopes.clone();
    let force_sleep = request
        .payload
        .get("force_sleep")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut ctx = HookContext::new(state.db_path.clone(), None);
    ctx.spawn_sleep = false;
    ctx.remote = Some(RemoteHookInput {
        resolved,
        transcript: request.transcript,
    });
    let store = state.open_store()?;
    let output = dispatch_hook(
        request.harness,
        request.event,
        &request.payload.to_string(),
        &HookDispatch {
            store: &store,
            embedder: state.embedder.as_ref(),
            ctx: &ctx,
            scope_override: Some(&write_scope),
        },
    )?;

    let pending_tokens = store.unconsolidated_token_count()?;
    let should_sleep = match request.event {
        HookEventKind::SessionStart => pending_tokens > 0,
        HookEventKind::Stop => {
            pending_tokens >= ctx.sleep_watermark_tokens || (force_sleep && pending_tokens > 0)
        }
        HookEventKind::PreInvocation | HookEventKind::PostToolUse => false,
    };
    if should_sleep {
        state.spawn_background_sleep(write_scope);
    }

    let rules_markdown = match request.event {
        HookEventKind::SessionStart | HookEventKind::PreInvocation => {
            Some(rules_markdown(&store, &read_scopes)?)
        }
        HookEventKind::Stop | HookEventKind::PostToolUse => None,
    };
    Ok(HookResponse {
        output,
        rules_markdown,
    })
}

fn rules_markdown(store: &MemoryStore, read_scopes: &[ScopeUri]) -> Result<String> {
    let mut spaces: Vec<ScopeUri> = Vec::new();
    for scope in read_scopes {
        let candidate = match scope.space_name() {
            Some(space) => ScopeUri::space_wildcard(space),
            None => scope.clone(),
        };
        if !spaces.contains(&candidate) {
            spaces.push(candidate);
        }
    }
    let rules = store.list_active_standing_rules_multi(&spaces, MAX_RULES)?;
    Ok(render_standing_rules_markdown(&rules))
}

fn require_text<'a>(raw: &'a str, field: &str) -> Result<&'a str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ElingError::InvalidInput(format!(
            "{field} must not be empty"
        )));
    }
    Ok(trimmed)
}

fn clamp_limit(limit: usize) -> usize {
    limit.min(MAX_RESULT_LIMIT)
}
