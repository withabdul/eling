use serde::Serialize;
use std::path::{Path, PathBuf};

use eling::core::config::ResolvedContext;
use eling::core::domain::ScopeUri;
use eling::core::error::Result;
use eling::http::decision::DecisionConfig;
use eling::http::embedder::EmbedderConfig;
use eling::http::llm::LlmConfig;
use eling::store::{MemoryStore, StoreStats};

#[derive(Debug, Serialize)]
struct StatusReport {
    db_path: PathBuf,
    db_size_bytes: u64,
    rules_md_path: Option<PathBuf>,
    rules_md_exists: bool,
    space: String,
    project: String,
    author_id: String,
    write_scope: ScopeUri,
    read_scopes: Vec<ScopeUri>,
    workspace_config_path: Option<PathBuf>,
    providers: ProviderStatus,
    active_scopes: StoreStats,
    database: StoreStats,
}

#[derive(Debug, Serialize)]
struct ProviderStatus {
    embed_provider: String,
    embed_model: String,
    embed_dims: Option<usize>,
    llm_provider: String,
    llm_model: String,
    decision_provider: String,
    decision_model: String,
    decision_pre_invocation_filter: bool,
}

pub fn handle_status_command(
    store: &MemoryStore,
    db_path: &Path,
    rules_md_path: Option<&Path>,
    resolved: &ResolvedContext,
    read_scopes: &[ScopeUri],
    json: bool,
) -> Result<()> {
    let db_size_bytes = std::fs::metadata(db_path).map(|m| m.len()).unwrap_or(0);
    let rules_md_exists = rules_md_path.is_some_and(Path::is_file);
    let embed_cfg = EmbedderConfig::from_env(true);
    let llm_cfg = LlmConfig::from_env();
    let decision_cfg = DecisionConfig::from_env();

    let report = StatusReport {
        db_path: db_path.to_path_buf(),
        db_size_bytes,
        rules_md_path: rules_md_path.map(Path::to_path_buf),
        rules_md_exists,
        space: resolved.space.clone(),
        project: resolved.project.clone(),
        author_id: resolved.author_id.clone(),
        write_scope: resolved.write_scope.clone(),
        read_scopes: read_scopes.to_vec(),
        workspace_config_path: resolved.workspace_config_path.clone(),
        providers: ProviderStatus {
            embed_provider: embed_cfg.provider,
            embed_model: embed_cfg.model,
            embed_dims: embed_cfg.target_dims,
            llm_provider: llm_cfg.provider,
            llm_model: llm_cfg.model,
            decision_provider: decision_cfg.provider,
            decision_model: decision_cfg.model,
            decision_pre_invocation_filter: decision_cfg.pre_invocation_filter,
        },
        active_scopes: store.store_stats(Some(read_scopes))?,
        database: store.store_stats(None)?,
    };

    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    println!("Eling Status");
    println!(
        "  DB:          {} ({} bytes)",
        report.db_path.display(),
        report.db_size_bytes
    );
    match &report.rules_md_path {
        Some(path) => println!(
            "  AGENTS.md:   {} ({})",
            path.display(),
            if report.rules_md_exists {
                "present"
            } else {
                "missing"
            }
        ),
        None => println!("  AGENTS.md:   (disabled)"),
    }
    println!(
        "  Context:     space={} project={} author={}",
        report.space, report.project, report.author_id
    );
    println!("  Write Scope: {}", report.write_scope.as_str());
    let read_list: Vec<&str> = report.read_scopes.iter().map(ScopeUri::as_str).collect();
    println!("  Read Scopes: {}", read_list.join(", "));
    if let Some(cfg_path) = &report.workspace_config_path {
        println!("  Workspace:   {}", cfg_path.display());
    }
    println!(
        "  Providers:   embed={}:{} (dims={}) | llm={}:{} | decision={}:{}",
        report.providers.embed_provider,
        report.providers.embed_model,
        report
            .providers
            .embed_dims
            .map_or_else(|| "full".to_string(), |d| d.to_string()),
        report.providers.llm_provider,
        report.providers.llm_model,
        report.providers.decision_provider,
        report.providers.decision_model
    );
    println!(
        "  Active:      events={} (unconsolidated={}, ~{} tok) | items={} (rules={}, unverified={}, contested={}) | vectors={}",
        report.active_scopes.events_total,
        report.active_scopes.events_unconsolidated,
        report.active_scopes.unconsolidated_tokens,
        report.active_scopes.items_active,
        report.active_scopes.items_standing_rules,
        report.active_scopes.items_unverified,
        report.active_scopes.items_contested,
        report.active_scopes.vectors_total
    );
    println!(
        "  Database:    scopes={} | events={} (unconsolidated={}) | items={} (rules={}, unverified={}, contested={}) | vectors={}",
        report.database.scopes_total,
        report.database.events_total,
        report.database.events_unconsolidated,
        report.database.items_active,
        report.database.items_standing_rules,
        report.database.items_unverified,
        report.database.items_contested,
        report.database.vectors_total
    );

    Ok(())
}
