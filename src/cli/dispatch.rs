use clap::Parser;

use eling::core::config::{
    load_global_config, resolve_context, resolve_db_path, resolve_redaction_config,
};
use eling::core::domain::ScopeUri;
use eling::core::error::Result;
use eling::core::redact::RedactionConfig;
use eling::remote::RemoteConfig;
use eling::server::{MemoryServer, ServeOptions};
use eling::store::MemoryStore;

use super::args::{Cli, Commands};
use super::embed::handle_embed_command;
use super::integrations::handle_integrations_command;
use super::memory::{
    handle_forget, handle_grep, handle_ingest, handle_recall, handle_remember, handle_timeline,
};
use super::ops::{
    handle_conflicts, handle_hook, handle_mcp, handle_migrate_db, handle_rules_sync, handle_sleep,
    handle_space, handle_trust,
};
use super::redact::handle_redact;
use super::remote::{run_remote, RemoteInvocation};
use super::resolve_read_scopes;
use super::resolve_rules_path;
use super::review::handle_review_command;
use super::status::handle_status_command;
use super::update::{handle_update_command, UpdateOptions};

fn serve(options: ServeOptions) -> Result<()> {
    let db_path = options.db_path.clone();
    let server = MemoryServer::bind(options)?;
    eprintln!(
        "eling server listening on http://{} (db: {})",
        server.local_addr(),
        db_path.display()
    );
    server.run()
}

pub(crate) fn run() -> Result<()> {
    let cli = Cli::parse();
    if let Commands::Embed { action } = cli.command {
        return handle_embed_command(action);
    }
    if let Commands::Integrations { action } = cli.command {
        return handle_integrations_command(action);
    }
    if let Commands::Update {
        check,
        target_version,
        force,
        json,
        repo,
    } = cli.command
    {
        return handle_update_command(UpdateOptions::from_cli(
            check,
            target_version,
            force,
            json,
            repo,
        ));
    }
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
    if let Commands::Serve { bind, token } = cli.command {
        return serve(ServeOptions {
            bind,
            token: token.unwrap_or_default(),
            db_path,
            redaction: resolve_redaction_config(None, &global_config),
        });
    }
    if let Some(remote) = RemoteConfig::from_env()? {
        return run_remote(
            &remote,
            cli.command,
            RemoteInvocation {
                resolved,
                rules_md_path,
                explicit_scope,
                cwd,
                space: cli.space,
                author: cli.author,
                global_config,
            },
        );
    }
    let mut store = MemoryStore::open(&db_path)?;
    store.set_redaction_config(resolve_redaction_config(cwd.as_deref(), &global_config));

    match cli.command {
        Commands::Ingest {
            role,
            session,
            occurred_at,
            verified,
            no_redact,
            stdin,
            text,
        } => {
            if no_redact {
                store.set_redaction_config(RedactionConfig::disabled());
            }
            handle_ingest(
                &store,
                resolved,
                role,
                session,
                occurred_at,
                verified,
                stdin,
                text,
            )
        }
        Commands::Remember {
            item_type,
            session,
            no_redact,
            stdin,
            json,
            content,
        } => {
            if no_redact {
                store.set_redaction_config(RedactionConfig::disabled());
            }
            handle_remember(
                &store,
                &resolved,
                rules_md_path.as_deref(),
                item_type.into(),
                session,
                stdin,
                json,
                content,
            )
        }
        Commands::Recall {
            author_filter,
            no_merge,
            all_projects,
            read_scopes,
            as_of,
            limit,
            recent,
            full,
            max_assistant_turns,
            max_context_chars,
            json,
            query,
        } => handle_recall(
            &store,
            &resolved,
            author_filter,
            no_merge,
            all_projects,
            &read_scopes,
            as_of,
            limit,
            recent,
            full,
            max_assistant_turns,
            max_context_chars,
            json,
            query,
        ),
        Commands::Grep {
            no_merge,
            all_projects,
            read_scopes,
            case_sensitive,
            limit,
            json,
            pattern,
        } => handle_grep(
            &store,
            &resolved,
            no_merge,
            all_projects,
            &read_scopes,
            case_sensitive,
            limit,
            json,
            pattern,
        ),
        Commands::Forget { query } => {
            handle_forget(&store, &resolved, rules_md_path.as_deref(), query)
        }
        Commands::Redact {
            apply,
            dry_run: _,
            all_scopes,
            no_merge,
            all_projects,
            read_scopes,
            json,
        } => handle_redact(
            &store,
            &resolved,
            rules_md_path.as_deref(),
            apply,
            all_scopes,
            no_merge,
            all_projects,
            &read_scopes,
            json,
        ),
        Commands::Timeline {
            author_filter,
            no_merge,
            all_projects,
            read_scopes,
            since,
            until,
            limit,
        } => handle_timeline(
            &store,
            &resolved,
            author_filter,
            no_merge,
            all_projects,
            &read_scopes,
            since,
            until,
            limit,
        ),
        Commands::Status {
            no_merge,
            all_projects,
            read_scopes,
            json,
        } => {
            let scopes = resolve_read_scopes(&resolved, no_merge, all_projects, &read_scopes)?;
            handle_status_command(
                &store,
                &db_path,
                rules_md_path.as_deref(),
                &resolved,
                &scopes,
                json,
            )
        }
        Commands::Sleep {
            batch_limit,
            reembed,
            semantic_dedup,
            llm_fold,
            json,
        } => handle_sleep(
            &store,
            resolved,
            rules_md_path,
            batch_limit,
            reembed,
            semantic_dedup,
            llm_fold,
            json,
        ),
        Commands::Review { action } => {
            handle_review_command(&store, &resolved, rules_md_path.as_deref(), action)
        }
        Commands::RulesSync => handle_rules_sync(&store, rules_md_path, explicit_scope.as_ref()),
        Commands::MigrateDb {
            source,
            rewrite_legacy_scope,
        } => handle_migrate_db(&store, &source, rewrite_legacy_scope),
        Commands::Space { action } => handle_space(
            &store,
            &db_path,
            &resolved,
            cwd,
            cli.author.as_deref(),
            action,
        ),
        Commands::Trust { limit } => handle_trust(&store, limit),
        Commands::Conflicts {
            no_merge,
            all_projects,
            read_scopes,
            limit,
        } => handle_conflicts(
            &store,
            &resolved,
            no_merge,
            all_projects,
            &read_scopes,
            limit,
        ),
        Commands::Hook { harness, event } => handle_hook(
            &store,
            db_path,
            rules_md_path,
            cli.space,
            cli.author,
            global_config,
            explicit_scope.as_ref(),
            harness.into(),
            event.into(),
        ),
        Commands::Embed { .. } => unreachable!("embed command handled before store open"),
        Commands::Integrations { .. } => {
            unreachable!("integrations command handled before store open")
        }
        Commands::Update { .. } => unreachable!("update command handled before store open"),
        Commands::Serve { .. } => unreachable!("serve command handled before store open"),
        Commands::Mcp => handle_mcp(
            &store,
            resolved,
            rules_md_path.as_deref(),
            explicit_scope,
            cli.space.is_some(),
        ),
    }
}
