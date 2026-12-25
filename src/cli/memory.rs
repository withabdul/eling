use std::path::Path;

use eling::core::config::ResolvedContext;
use eling::core::domain::{
    ActorRole, ItemType, MemoryEvent, NewEvent, RecallQuery, RecallResult, VerificationStatus,
};
use eling::core::error::Result;
use eling::core::fast_path::{
    store_remembered_item, sync_standing_rules_file, RememberOutcome, RememberRequest,
};
use eling::http::embedder::EmbedderConfig;
use eling::retrieval::{
    focus_recall_result, render_focused_context_blocks, ContextFocusConfig, HybridRetriever,
};
use eling::store::MemoryStore;

use super::{resolve_read_scopes, resolve_text_input};

#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_ingest(
    store: &MemoryStore,
    resolved: ResolvedContext,
    role: Option<String>,
    session: String,
    occurred_at: Option<String>,
    verified: bool,
    stdin: bool,
    text: Option<String>,
) -> Result<()> {
    let content_raw = resolve_text_input(text, stdin, "text")?;
    let author_id = resolved.author_id.clone();
    let actor_role = match role.as_deref() {
        Some(raw) => ActorRole::parse(raw),
        None => ActorRole::from_legacy_author(&author_id),
    };
    let verification_status = if verified {
        VerificationStatus::UserConfirmed
    } else {
        VerificationStatus::Unverified
    };
    let event = store.append_event(NewEvent {
        session_id: session,
        scope_uri: resolved.write_scope,
        author_id,
        actor_role,
        content_raw,
        occurred_at,
        verification_status,
        idempotency_key: None,
    })?;
    println!("{}", serde_json::to_string(&event)?);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_remember(
    store: &MemoryStore,
    resolved: &ResolvedContext,
    rules_md_path: Option<&Path>,
    item_type: ItemType,
    session: String,
    stdin: bool,
    json: bool,
    content: Option<String>,
) -> Result<()> {
    let trimmed = resolve_text_input(content, stdin, "content")?;
    let author_id = resolved.author_id.clone();
    let outcome = store_remembered_item(
        store,
        RememberRequest {
            scope_uri: &resolved.write_scope,
            session_id: &session,
            author_id: &author_id,
            raw_content: &trimmed,
            item_content: trimmed.clone(),
            item_type,
        },
        rules_md_path,
    )?;
    print_remember_outcome(&outcome, json)
}

pub(super) fn print_remember_outcome(outcome: &RememberOutcome, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(outcome)?);
    } else if outcome.kept_existing {
        println!(
            "Kept higher-ranked existing {} [id={}]: {}",
            outcome.item.item_type.as_str(),
            outcome.item.id,
            outcome.item.content
        );
    } else if let Some(ref conflict_id) = outcome.contested_with_id {
        println!(
            "Stored CONTESTED {} [id={}, conflicts_with={}]: {}",
            outcome.item.item_type.as_str(),
            outcome.item.id,
            conflict_id,
            outcome.item.content
        );
    } else if let Some(ref old_id) = outcome.superseded_id {
        println!(
            "Stored {} [id={}, supersedes={}]: {}",
            outcome.item.item_type.as_str(),
            outcome.item.id,
            old_id,
            outcome.item.content
        );
    } else {
        println!(
            "Stored {} [id={}]: {}",
            outcome.item.item_type.as_str(),
            outcome.item.id,
            outcome.item.content
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_recall(
    store: &MemoryStore,
    resolved: &ResolvedContext,
    author_filter: Option<String>,
    no_merge: bool,
    all_projects: bool,
    read_scopes: &[String],
    as_of: Option<String>,
    limit: usize,
    recent: usize,
    full: bool,
    max_assistant_turns: Option<usize>,
    max_context_chars: Option<usize>,
    json: bool,
    query: String,
) -> Result<()> {
    let embedder = EmbedderConfig::from_env(true).build();
    let retriever = HybridRetriever::new(store, embedder.as_ref());
    let mut req = RecallQuery::new(query, resolved.write_scope.clone());
    req.read_scopes = resolve_read_scopes(resolved, no_merge, all_projects, read_scopes)?;
    req.author_filter = author_filter;
    req.as_of = as_of;
    req.limit = limit;
    req.raw_slot_limit = limit.div_ceil(2);
    req.recent_turns_limit = recent;
    let result = retriever.recall(&req)?;
    let focus_cfg = resolve_focus_config(full, max_assistant_turns, max_context_chars);
    print_recall_result(&req.text, result, focus_cfg, json)
}

pub(super) fn resolve_focus_config(
    full: bool,
    max_assistant_turns: Option<usize>,
    max_context_chars: Option<usize>,
) -> ContextFocusConfig {
    let mut focus_cfg = ContextFocusConfig::from_env();
    if full {
        focus_cfg.enabled = false;
    }
    if let Some(turns) = max_assistant_turns {
        focus_cfg.max_assistant_turns = turns;
    }
    if let Some(chars) = max_context_chars {
        focus_cfg.max_context_chars = chars;
    }
    focus_cfg
}

pub(super) fn print_recall_result(
    query: &str,
    result: RecallResult,
    focus_cfg: ContextFocusConfig,
    json: bool,
) -> Result<()> {
    if json {
        let output = if focus_cfg.enabled {
            focus_recall_result(query, &result, focus_cfg)
        } else {
            result
        };
        println!("{}", serde_json::to_string_pretty(&output)?);
    } else {
        println!(
            "{}",
            render_focused_context_blocks(query, &result, true, focus_cfg)
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_grep(
    store: &MemoryStore,
    resolved: &ResolvedContext,
    no_merge: bool,
    all_projects: bool,
    read_scopes: &[String],
    case_sensitive: bool,
    limit: usize,
    json: bool,
    pattern: String,
) -> Result<()> {
    let scopes = resolve_read_scopes(resolved, no_merge, all_projects, read_scopes)?;
    let events = store.grep_literal_multi(&pattern, &scopes, case_sensitive, limit)?;
    print_grep_matches(&events, json)
}

pub(super) fn print_grep_matches(events: &[MemoryEvent], json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(events)?);
    } else if events.is_empty() {
        println!("No literal memory matches found.");
    } else {
        println!("[MEMORY GREP MATCHES]");
        for e in events {
            println!(
                "- [{} | {} | {} | {} | {}] {}",
                e.occurred_at,
                e.id,
                e.author_id,
                e.scope_uri.as_str(),
                e.verification_status.as_str(),
                e.content_raw.replace('\n', " ")
            );
        }
    }
    Ok(())
}

pub(crate) fn handle_forget(
    store: &MemoryStore,
    resolved: &ResolvedContext,
    rules_md_path: Option<&Path>,
    query: String,
) -> Result<()> {
    let report = store.forget_matching(&query, &resolved.write_scope)?;
    if let Some(rules_path) = rules_md_path {
        sync_standing_rules_file(store, None, rules_path)?;
    }
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_timeline(
    store: &MemoryStore,
    resolved: &ResolvedContext,
    author_filter: Option<String>,
    no_merge: bool,
    all_projects: bool,
    read_scopes: &[String],
    since: Option<String>,
    until: Option<String>,
    limit: usize,
) -> Result<()> {
    let scopes = resolve_read_scopes(resolved, no_merge, all_projects, read_scopes)?;
    let events = store.timeline_multi(
        &scopes,
        author_filter.as_deref(),
        since.as_deref(),
        until.as_deref(),
        limit,
    )?;
    println!("{}", serde_json::to_string_pretty(&events)?);
    Ok(())
}
