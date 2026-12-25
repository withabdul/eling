use std::io::{self, Read};
use std::path::{Path, PathBuf};

use eling::core::config::{
    write_workspace_config, GlobalConfig, ResolvedContext, WorkspaceConfig, DEFAULT_SPACE,
};
use eling::core::domain::{sanitize_slug, ScopeUri};
use eling::core::error::Result;
use eling::core::fast_path::sync_standing_rules_file;
use eling::hooks::{
    dispatch_hook, system_pid_alive, HookContext, HookDispatch, HookEventKind, HookHarness,
};
use eling::http::decision::DecisionConfig;
use eling::http::embedder::EmbedderConfig;
use eling::http::llm::LlmConfig;
use eling::mcp::McpServer;
use eling::sleep::{ConsolidatorConfig, SleepConsolidator};
use eling::store::MemoryStore;

use super::args::SpaceCommands;
use super::resolve_read_scopes;

#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_sleep(
    store: &MemoryStore,
    resolved: ResolvedContext,
    rules_md_path: Option<PathBuf>,
    batch_limit: usize,
    reembed: bool,
    semantic_dedup: bool,
    llm_fold: bool,
    json: bool,
) -> Result<()> {
    let embedder = EmbedderConfig::from_env_for_sleep().build();
    let llm = LlmConfig::from_env().build();
    let decision = DecisionConfig::from_env().build();
    let mut config = ConsolidatorConfig::new(resolved.write_scope, rules_md_path);
    config.batch_limit = batch_limit;
    config.reembed = reembed;
    if semantic_dedup {
        config.semantic_dedup = true;
    }
    if llm_fold {
        config.llm_fold = true;
    }
    let consolidator = SleepConsolidator::new(store, llm.as_ref(), embedder.as_ref(), config)
        .with_decision_client(decision.as_ref());
    let report = consolidator.run_once(std::process::id(), system_pid_alive)?;
    if json {
        println!("{}", serde_json::to_string(&report)?);
    }
    Ok(())
}

pub(crate) fn handle_rules_sync(
    store: &MemoryStore,
    rules_md_path: Option<PathBuf>,
    explicit_scope: Option<&ScopeUri>,
) -> Result<()> {
    let target = rules_md_path.unwrap_or_else(|| PathBuf::from("rules/AGENTS.md"));
    sync_standing_rules_file(store, explicit_scope, &target)?;
    Ok(())
}

pub(crate) fn handle_migrate_db(
    store: &MemoryStore,
    source: &Path,
    rewrite_legacy_scope: bool,
) -> Result<()> {
    let report = store.import_from_db(source, rewrite_legacy_scope)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

pub(crate) fn handle_space(
    store: &MemoryStore,
    db_path: &Path,
    resolved: &ResolvedContext,
    cwd: Option<PathBuf>,
    author: Option<&str>,
    action: SpaceCommands,
) -> Result<()> {
    match action {
        SpaceCommands::Show => {
            let payload = serde_json::json!({
                "db_path": db_path,
                "space": resolved.space,
                "project": resolved.project,
                "write_scope": resolved.write_scope,
                "read_scopes": resolved.read_scopes,
                "author_id": resolved.author_id,
                "workspace_config_path": resolved.workspace_config_path,
            });
            println!("{}", serde_json::to_string_pretty(&payload)?);
        }
        SpaceCommands::List => {
            let scopes = store.list_scopes()?;
            println!("{}", serde_json::to_string_pretty(&scopes)?);
        }
        SpaceCommands::Init {
            name,
            project,
            read_spaces,
        } => init_space(cwd, author, &name, project, read_spaces)?,
    }
    Ok(())
}

pub(super) fn init_space(
    cwd: Option<PathBuf>,
    author: Option<&str>,
    name: &str,
    project: Option<String>,
    read_spaces: Vec<String>,
) -> Result<()> {
    let target_dir = cwd.unwrap_or_else(|| PathBuf::from("."));
    let space_slug = sanitize_slug(name, DEFAULT_SPACE);
    let mut final_read_spaces: Vec<String> = read_spaces
        .into_iter()
        .map(|s| sanitize_slug(&s, DEFAULT_SPACE))
        .collect();
    if final_read_spaces.is_empty() && space_slug != DEFAULT_SPACE {
        final_read_spaces.push(space_slug.clone());
        final_read_spaces.push(DEFAULT_SPACE.to_string());
    }
    let config = WorkspaceConfig {
        space: Some(space_slug),
        project: project.map(|p| sanitize_slug(&p, "default")),
        read_spaces: final_read_spaces,
        author: author.map(|a| sanitize_slug(a, "me")),
        redaction: None,
    };
    let written = write_workspace_config(&target_dir, &config)?;
    let payload = serde_json::json!({
        "path": written,
        "config": config,
    });
    println!("{}", serde_json::to_string_pretty(&payload)?);
    Ok(())
}

pub(crate) fn handle_trust(store: &MemoryStore, limit: usize) -> Result<()> {
    let records = store.list_author_trust(limit)?;
    println!("{}", serde_json::to_string_pretty(&records)?);
    Ok(())
}

pub(crate) fn handle_conflicts(
    store: &MemoryStore,
    resolved: &ResolvedContext,
    no_merge: bool,
    all_projects: bool,
    read_scopes: &[String],
    limit: usize,
) -> Result<()> {
    let scopes = resolve_read_scopes(resolved, no_merge, all_projects, read_scopes)?;
    let items = store.list_contested_items_multi(&scopes, limit)?;
    println!("{}", serde_json::to_string_pretty(&items)?);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_hook(
    store: &MemoryStore,
    db_path: PathBuf,
    rules_md_path: Option<PathBuf>,
    default_space: Option<String>,
    default_author: Option<String>,
    global_config: GlobalConfig,
    scope_override: Option<&ScopeUri>,
    harness: HookHarness,
    event: HookEventKind,
) -> Result<()> {
    let raw = read_hook_payload()?;
    let mut ctx = HookContext::new(db_path, rules_md_path);
    ctx.default_space = default_space;
    ctx.default_author = default_author;
    ctx.global_config = global_config;
    let embedder = EmbedderConfig::from_env(true).build();
    let dispatch = HookDispatch {
        store,
        embedder: embedder.as_ref(),
        ctx: &ctx,
        scope_override,
    };
    let out = dispatch_hook(harness, event, &raw, &dispatch)?;
    println!("{}", serde_json::to_string(&out)?);
    Ok(())
}

pub(super) fn read_hook_payload() -> Result<String> {
    let mut stdin_buf = String::new();
    io::stdin().read_to_string(&mut stdin_buf)?;
    let trimmed = stdin_buf.trim_start_matches('\u{feff}').trim();
    Ok(if trimmed.is_empty() { "{}" } else { trimmed }.to_string())
}

pub(crate) fn handle_mcp(
    store: &MemoryStore,
    resolved: ResolvedContext,
    rules_md_path: Option<&Path>,
    explicit_scope: Option<ScopeUri>,
    has_explicit_space: bool,
) -> Result<()> {
    eprintln!(
        "eling warning: `eling mcp` is deprecated and will be removed in a future release; use the `eling` CLI with hooks and the `eling` skill instead."
    );
    let embedder = EmbedderConfig::from_env(true).build();
    let (default_scope, read_scopes) = if let Some(scope) = explicit_scope {
        (scope.clone(), vec![scope])
    } else if has_explicit_space || resolved.workspace_config_path.is_some() {
        (resolved.write_scope, resolved.read_scopes)
    } else {
        let wildcard = ScopeUri::space_wildcard(&resolved.space);
        let mut scopes = vec![wildcard.clone()];
        if resolved.space != DEFAULT_SPACE {
            scopes.push(ScopeUri::space_wildcard(DEFAULT_SPACE));
        }
        (wildcard, scopes)
    };
    let server = McpServer::new(store, embedder.as_ref(), default_scope, rules_md_path)
        .with_author(resolved.author_id)
        .with_read_scopes(read_scopes);
    let stdin = io::stdin();
    let stdout = io::stdout();
    server.serve_stdio(stdin.lock(), stdout.lock())?;
    Ok(())
}
