mod cli_review;

use clap::{Parser, Subcommand, ValueEnum};
use std::io::{self, Read};
use std::path::PathBuf;

use cli_review::{handle_review_command, ReviewCommands};
use eling::core::config::{
    default_eling_dir, load_global_config, resolve_context, resolve_db_path,
    write_workspace_config, WorkspaceConfig, DEFAULT_SPACE,
};
use eling::core::domain::{
    sanitize_slug, ActorRole, NewEvent, RecallQuery, ScopeUri, VerificationStatus,
};
use eling::core::error::Result;
use eling::core::fast_path::sync_standing_rules_file;
use eling::hooks::{
    dispatch_hook, system_pid_alive, HookContext, HookDispatch, HookEventKind, HookHarness,
};
use eling::http::decision::DecisionConfig;
use eling::http::embedder::EmbedderConfig;
use eling::http::llm::LlmConfig;
use eling::mcp::McpServer;
use eling::retrieval::{render_context_blocks, HybridRetriever};
use eling::sleep::{ConsolidatorConfig, SleepConsolidator};
use eling::store::MemoryStore;

#[derive(Debug, Parser)]
#[command(
    name = "eling",
    version,
    about = "Local-first centralized AI memory engine with spaces and provenance"
)]
struct Cli {
    #[arg(long, env = "ELING_DB_PATH")]
    db: Option<PathBuf>,

    #[arg(long, env = "ELING_RULES_PATH")]
    rules_md: Option<PathBuf>,

    #[arg(long, env = "ELING_SCOPE_URI")]
    scope: Option<String>,

    #[arg(long, env = "ELING_SPACE")]
    space: Option<String>,

    #[arg(long, env = "ELING_AUTHOR")]
    author: Option<String>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    Ingest {
        #[arg(long)]
        author: Option<String>,
        #[arg(long)]
        role: Option<String>,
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
        author_filter: Option<String>,
        #[arg(long)]
        no_merge: bool,
        #[arg(long)]
        as_of: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
        #[arg(long, default_value_t = 3)]
        recent: usize,
        #[arg(long)]
        json: bool,
        query: String,
    },
    Grep {
        #[arg(long)]
        no_merge: bool,
        #[arg(long)]
        case_sensitive: bool,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        json: bool,
        pattern: String,
    },
    Forget {
        query: String,
    },
    Timeline {
        #[arg(long)]
        author_filter: Option<String>,
        #[arg(long)]
        no_merge: bool,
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
        reembed: bool,
        #[arg(long)]
        semantic_dedup: bool,
        #[arg(long)]
        llm_fold: bool,
        #[arg(long)]
        json: bool,
    },
    Review {
        #[command(subcommand)]
        action: ReviewCommands,
    },
    RulesSync,
    MigrateDb {
        source: PathBuf,
        #[arg(long)]
        rewrite_legacy_scope: bool,
    },
    Space {
        #[command(subcommand)]
        action: SpaceCommands,
    },
    Trust {
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    Conflicts {
        #[arg(long)]
        no_merge: bool,
        #[arg(long, default_value_t = 25)]
        limit: usize,
    },
    Hook {
        #[arg(long, value_enum, default_value_t = HookHarnessArg::Antigravity)]
        harness: HookHarnessArg,
        #[arg(value_enum)]
        event: HookEventArg,
    },
    Mcp,
}

#[derive(Debug, Subcommand)]
enum SpaceCommands {
    Show,
    List,
    Init {
        name: String,
        #[arg(long)]
        project: Option<String>,
        #[arg(long = "read-space")]
        read_spaces: Vec<String>,
        #[arg(long)]
        author: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum HookHarnessArg {
    Antigravity,
    Codex,
    Cursor,
}

impl From<HookHarnessArg> for HookHarness {
    fn from(value: HookHarnessArg) -> Self {
        match value {
            HookHarnessArg::Antigravity => Self::Antigravity,
            HookHarnessArg::Codex => Self::Codex,
            HookHarnessArg::Cursor => Self::Cursor,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum HookEventArg {
    SessionStart,
    PreInvocation,
    Stop,
    PostToolUse,
}

impl From<HookEventArg> for HookEventKind {
    fn from(value: HookEventArg) -> Self {
        match value {
            HookEventArg::SessionStart => Self::SessionStart,
            HookEventArg::PreInvocation => Self::PreInvocation,
            HookEventArg::Stop => Self::Stop,
            HookEventArg::PostToolUse => Self::PostToolUse,
        }
    }
}

fn main() {
    if let Err(err) = run() {
        eprintln!("eling error: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let global_config = load_global_config(None);
    let db_path = resolve_db_path(cli.db, &global_config);
    let rules_md_path = resolve_rules_path(cli.rules_md);
    let explicit_scope = cli.scope.as_deref().map(ScopeUri::parse).transpose()?;
    let cwd = std::env::current_dir().ok();
    let resolved = resolve_context(
        cwd.as_deref(),
        explicit_scope.as_ref(),
        cli.space.as_deref(),
        cli.author.as_deref(),
        &global_config,
    );
    let store = MemoryStore::open(&db_path)?;

    match cli.command {
        Commands::Ingest {
            author,
            role,
            session,
            occurred_at,
            verified,
            text,
        } => {
            let author_id = author.unwrap_or_else(|| resolved.author_id.clone());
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
                content_raw: text,
                occurred_at,
                verification_status,
                idempotency_key: None,
            })?;
            println!("{}", serde_json::to_string(&event)?);
        }
        Commands::Recall {
            author_filter,
            no_merge,
            as_of,
            limit,
            recent,
            json,
            query,
        } => {
            let embedder = EmbedderConfig::from_env(true).build();
            let retriever = HybridRetriever::new(&store, embedder.as_ref());
            let mut req = RecallQuery::new(query, resolved.write_scope.clone());
            req.read_scopes = if no_merge {
                vec![resolved.write_scope]
            } else {
                resolved.read_scopes
            };
            req.author_filter = author_filter;
            req.as_of = as_of;
            req.limit = limit;
            req.recent_turns_limit = recent;
            let result = retriever.recall(&req)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&result)?);
            } else {
                println!("{}", render_context_blocks(&result, true));
            }
        }
        Commands::Grep {
            no_merge,
            case_sensitive,
            limit,
            json,
            pattern,
        } => {
            let scopes = if no_merge {
                vec![resolved.write_scope]
            } else {
                resolved.read_scopes
            };
            let events = store.grep_literal_multi(&pattern, &scopes, case_sensitive, limit)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&events)?);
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
        }
        Commands::Forget { query } => {
            let report = store.forget_matching(&query, &resolved.write_scope)?;
            if let Some(ref rules_path) = rules_md_path {
                sync_standing_rules_file(&store, None, rules_path)?;
            }
            println!("{}", serde_json::to_string(&report)?);
        }
        Commands::Timeline {
            author_filter,
            no_merge,
            since,
            until,
            limit,
        } => {
            let scopes = if no_merge {
                vec![resolved.write_scope]
            } else {
                resolved.read_scopes
            };
            let events = store.timeline_multi(
                &scopes,
                author_filter.as_deref(),
                since.as_deref(),
                until.as_deref(),
                limit,
            )?;
            println!("{}", serde_json::to_string_pretty(&events)?);
        }
        Commands::Sleep {
            batch_limit,
            reembed,
            semantic_dedup,
            llm_fold,
            json,
        } => {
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
            let consolidator =
                SleepConsolidator::new(&store, llm.as_ref(), embedder.as_ref(), config)
                    .with_decision_client(decision.as_ref());
            let report = consolidator.run_once(std::process::id(), system_pid_alive)?;
            if json {
                println!("{}", serde_json::to_string(&report)?);
            }
        }
        Commands::Review { action } => {
            handle_review_command(&store, &resolved, rules_md_path.as_deref(), action)?;
        }
        Commands::RulesSync => {
            let target = rules_md_path.unwrap_or_else(|| PathBuf::from("rules/AGENTS.md"));
            sync_standing_rules_file(&store, explicit_scope.as_ref(), &target)?;
        }
        Commands::MigrateDb {
            source,
            rewrite_legacy_scope,
        } => {
            let report = store.import_from_db(&source, rewrite_legacy_scope)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Commands::Space { action } => match action {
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
                author,
            } => {
                let target_dir = cwd.unwrap_or_else(|| PathBuf::from("."));
                let space_slug = sanitize_slug(&name, DEFAULT_SPACE);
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
                    author: author.map(|a| sanitize_slug(&a, "me")),
                };
                let written = write_workspace_config(&target_dir, &config)?;
                let payload = serde_json::json!({
                    "path": written,
                    "config": config,
                });
                println!("{}", serde_json::to_string_pretty(&payload)?);
            }
        },
        Commands::Trust { limit } => {
            let records = store.list_author_trust(limit)?;
            println!("{}", serde_json::to_string_pretty(&records)?);
        }
        Commands::Conflicts { no_merge, limit } => {
            let scopes = if no_merge {
                vec![resolved.write_scope]
            } else {
                resolved.read_scopes
            };
            let items = store.list_contested_items_multi(&scopes, limit)?;
            println!("{}", serde_json::to_string_pretty(&items)?);
        }
        Commands::Hook { harness, event } => {
            let mut stdin_buf = String::new();
            io::stdin().read_to_string(&mut stdin_buf)?;
            let trimmed = stdin_buf.trim_start_matches('\u{feff}').trim();
            let raw = if trimmed.is_empty() { "{}" } else { trimmed };
            let mut ctx = HookContext::new(db_path, rules_md_path);
            ctx.default_space = cli.space;
            ctx.default_author = cli.author;
            ctx.global_config = global_config;
            let embedder = EmbedderConfig::from_env(true).build();
            let dispatch = HookDispatch {
                store: &store,
                embedder: embedder.as_ref(),
                ctx: &ctx,
                scope_override: explicit_scope.as_ref(),
            };
            let out = dispatch_hook(harness.into(), event.into(), raw, &dispatch)?;
            println!("{}", serde_json::to_string(&out)?);
        }
        Commands::Mcp => {
            let embedder = EmbedderConfig::from_env(true).build();
            let (default_scope, read_scopes) = if let Some(scope) = explicit_scope {
                (scope.clone(), vec![scope])
            } else if cli.space.is_some() || resolved.workspace_config_path.is_some() {
                (resolved.write_scope, resolved.read_scopes)
            } else {
                let wildcard = ScopeUri::space_wildcard(&resolved.space);
                let mut scopes = vec![wildcard.clone()];
                if resolved.space != DEFAULT_SPACE {
                    scopes.push(ScopeUri::space_wildcard(DEFAULT_SPACE));
                }
                (wildcard, scopes)
            };
            let server = McpServer::new(
                &store,
                embedder.as_ref(),
                default_scope,
                rules_md_path.as_deref(),
            )
            .with_author(resolved.author_id)
            .with_read_scopes(read_scopes);
            let stdin = io::stdin();
            let stdout = io::stdout();
            server.serve_stdio(stdin.lock(), stdout.lock())?;
        }
    }

    Ok(())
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
    default_eling_dir().map(|dir| dir.join("AGENTS.md"))
}
