use clap::{Parser, Subcommand, ValueEnum};
use std::io::{self, Read};
use std::path::PathBuf;

use eling::consolidator::{ConsolidatorConfig, LlmConfig, SleepConsolidator};
use eling::domain::{NewEvent, RecallQuery, ScopeUri, VerificationStatus};
use eling::embedder::EmbedderConfig;
use eling::error::Result;
use eling::fast_path::sync_standing_rules_file;
use eling::hooks::{
    handle_post_tool_use, handle_pre_invocation, handle_session_start, handle_stop,
    system_pid_alive, CommonHookInput, HookContext, PostToolUseInput, PreInvocationInput,
    StopHookInput,
};
use eling::mcp::McpServer;
use eling::retrieval::{render_context_blocks, HybridRetriever};
use eling::store::MemoryStore;

#[derive(Debug, Parser)]
#[command(name = "eling", version, about = "Local-first high-recall AI memory engine")]
struct Cli {
    #[arg(long, env = "ELING_DB_PATH")]
    db: Option<PathBuf>,

    #[arg(long, env = "ELING_RULES_PATH")]
    rules_md: Option<PathBuf>,

    #[arg(long, env = "ELING_SCOPE_URI")]
    scope: Option<String>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    Ingest {
        #[arg(long, default_value = "user")]
        author: String,
        #[arg(long, default_value = "cli-session")]
        session: String,
        #[arg(long)]
        occurred_at: Option<String>,
        #[arg(long)]
        verified: bool,
        text: String,
    },
    Recall {
        #[arg(long)]
        as_of: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
        #[arg(long)]
        json: bool,
        query: String,
    },
    Forget {
        query: String,
    },
    Timeline {
        #[arg(long)]
        since: Option<String>,
        #[arg(long)]
        until: Option<String>,
        #[arg(long, default_value_t = 25)]
        limit: usize,
    },
    Sleep {
        #[arg(long, default_value_t = 100)]
        batch_limit: usize,
        #[arg(long)]
        json: bool,
    },
    RulesSync,
    Hook {
        #[arg(value_enum)]
        event: HookEventArg,
    },
    Mcp,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum HookEventArg {
    SessionStart,
    PreInvocation,
    Stop,
    PostToolUse,
}

fn main() {
    if let Err(err) = run() {
        eprintln!("eling error: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let db_path = resolve_db_path(cli.db);
    let rules_md_path = resolve_rules_path(cli.rules_md);
    let scope = resolve_cli_scope(cli.scope.as_deref())?;
    let store = MemoryStore::open(&db_path)?;

    match cli.command {
        Commands::Ingest {
            author,
            session,
            occurred_at,
            verified,
            text,
        } => {
            let verification_status = if verified {
                VerificationStatus::UserConfirmed
            } else {
                VerificationStatus::Unverified
            };
            let event = store.append_event(NewEvent {
                session_id: session,
                scope_uri: scope,
                author_id: author,
                content_raw: text,
                occurred_at,
                verification_status,
                idempotency_key: None,
            })?;
            println!("{}", serde_json::to_string(&event)?);
        }
        Commands::Recall {
            as_of,
            limit,
            json,
            query,
        } => {
            let embedder = EmbedderConfig::from_env(true).build();
            let retriever = HybridRetriever::new(&store, embedder.as_ref());
            let mut req = RecallQuery::new(query, scope);
            req.as_of = as_of;
            req.limit = limit;
            let result = retriever.recall(&req)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&result)?);
            } else {
                println!("{}", render_context_blocks(&result, true));
            }
        }
        Commands::Forget { query } => {
            let report = store.forget_matching(&query, &scope)?;
            if let Some(ref rules_path) = rules_md_path {
                sync_standing_rules_file(&store, &scope, rules_path)?;
            }
            println!("{}", serde_json::to_string(&report)?);
        }
        Commands::Timeline {
            since,
            until,
            limit,
        } => {
            let events = store.timeline(&scope, since.as_deref(), until.as_deref(), limit)?;
            println!("{}", serde_json::to_string_pretty(&events)?);
        }
        Commands::Sleep { batch_limit, json } => {
            let embedder = EmbedderConfig::from_env(true).build();
            let llm = LlmConfig::from_env().build();
            let mut config = ConsolidatorConfig::new(scope, rules_md_path);
            config.batch_limit = batch_limit;
            let consolidator = SleepConsolidator::new(&store, llm.as_ref(), embedder.as_ref(), config);
            let report = consolidator.run_once(std::process::id(), system_pid_alive)?;
            if json {
                println!("{}", serde_json::to_string(&report)?);
            }
        }
        Commands::RulesSync => {
            let target = rules_md_path.unwrap_or_else(|| PathBuf::from("rules/AGENTS.md"));
            let wildcard = ScopeUri::parse("user:me/proj:*").unwrap_or(scope);
            sync_standing_rules_file(&store, &wildcard, &target)?;
        }
        Commands::Hook { event } => {
            let mut stdin_buf = String::new();
            io::stdin().read_to_string(&mut stdin_buf)?;
            let trimmed = stdin_buf.trim_start_matches('\u{feff}').trim();
            let raw = if trimmed.is_empty() { "{}" } else { trimmed };
            let ctx = HookContext::new(db_path, rules_md_path);
            let scope_override = cli.scope.as_deref().and_then(|s| ScopeUri::parse(s).ok());

            match event {
                HookEventArg::SessionStart => {
                    let input: CommonHookInput = serde_json::from_str(raw).unwrap_or_default();
                    let out = handle_session_start(&store, &input, &ctx)?;
                    println!("{}", serde_json::to_string(&out)?);
                }
                HookEventArg::PreInvocation => {
                    let input: PreInvocationInput = serde_json::from_str(raw).unwrap_or_default();
                    let embedder = EmbedderConfig::from_env(true).build();
                    let out = handle_pre_invocation(
                        &store,
                        embedder.as_ref(),
                        &input,
                        &ctx,
                        scope_override.as_ref(),
                    )?;
                    println!("{}", serde_json::to_string(&out)?);
                }
                HookEventArg::Stop => {
                    let input: StopHookInput = serde_json::from_str(raw).unwrap_or_default();
                    let out = handle_stop(&store, &input, &ctx, scope_override.as_ref())?;
                    println!("{}", serde_json::to_string(&out)?);
                }
                HookEventArg::PostToolUse => {
                    let input: PostToolUseInput = serde_json::from_str(raw).unwrap_or_default();
                    let out = handle_post_tool_use(&store, &input, scope_override.as_ref())?;
                    println!("{}", serde_json::to_string(&out)?);
                }
            }
        }
        Commands::Mcp => {
            let embedder = EmbedderConfig::from_env(true).build();
            let wildcard = ScopeUri::parse("user:me/proj:*").unwrap_or(scope);
            let server = McpServer::new(
                &store,
                embedder.as_ref(),
                wildcard,
                rules_md_path.as_deref(),
            );
            let stdin = io::stdin();
            let stdout = io::stdout();
            server.serve_stdio(stdin.lock(), stdout.lock())?;
        }
    }

    Ok(())
}

fn resolve_db_path(explicit: Option<PathBuf>) -> PathBuf {
    if let Some(p) = explicit {
        return p;
    }
    if let Ok(plugin_data) = std::env::var("PLUGIN_DATA") {
        if !plugin_data.trim().is_empty() {
            return PathBuf::from(plugin_data).join("memory.db");
        }
    }
    PathBuf::from("eling.db")
}

fn resolve_rules_path(explicit: Option<PathBuf>) -> Option<PathBuf> {
    if explicit.is_some() {
        return explicit;
    }
    if let Ok(plugin_root) = std::env::var("PLUGIN_ROOT") {
        if !plugin_root.trim().is_empty() {
            return Some(PathBuf::from(plugin_root).join("rules").join("AGENTS.md"));
        }
    }
    None
}

fn resolve_cli_scope(explicit: Option<&str>) -> Result<ScopeUri> {
    if let Some(raw) = explicit {
        return ScopeUri::parse(raw);
    }
    if let Ok(cwd) = std::env::current_dir() {
        if let Some(name) = cwd.file_name().and_then(|n| n.to_str()) {
            return Ok(ScopeUri::default_personal(name));
        }
    }
    Ok(ScopeUri::default_personal("default"))
}
