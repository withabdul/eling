use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use eling::core::config::{default_eling_dir, GlobalConfig, ResolvedContext};
use eling::core::domain::{ForgetReport, MemoryEvent, RecallResult, ScopeUri};
use eling::core::error::{ElingError, Result};
use eling::core::fast_path::{write_rules_file, RememberOutcome};
use eling::hooks::{HookContext, HookEventKind, HookHarness};
use eling::remote::{run_remote_hook, RemoteClient, RemoteConfig, RemoteHookCall, SERVER_URL_ENV};
use eling::server::api::{
    ForgetRequest, GrepRequest, IngestRequest, RecallRequest, RememberApiRequest, RulesResponse,
    ScopeRequest, ScopeSelector, SleepRequest, StatusResponse, TimelineRequest,
};
use eling::sleep::SleepReport;

use super::args::{Commands, SpaceCommands};
use super::memory::{
    print_grep_matches, print_recall_result, print_remember_outcome, resolve_focus_config,
};
use super::ops::{init_space, read_hook_payload};
use super::status::{print_status_report, StatusReport};
use super::{resolve_read_scopes, resolve_text_input};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);
const SLEEP_TIMEOUT: Duration = Duration::from_secs(600);
const HOOK_TIMEOUT: Duration = Duration::from_secs(4);

pub(crate) struct RemoteInvocation {
    pub(crate) resolved: ResolvedContext,
    pub(crate) rules_md_path: Option<PathBuf>,
    pub(crate) explicit_scope: Option<ScopeUri>,
    pub(crate) cwd: Option<PathBuf>,
    pub(crate) space: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) global_config: GlobalConfig,
}

impl RemoteInvocation {
    fn write_selector(&self) -> ScopeSelector {
        ScopeSelector::from_resolved(&self.resolved, &self.resolved.read_scopes)
    }

    fn read_selector(
        &self,
        no_merge: bool,
        all_projects: bool,
        read_scopes: &[String],
    ) -> Result<ScopeSelector> {
        let scopes = resolve_read_scopes(&self.resolved, no_merge, all_projects, read_scopes)?;
        Ok(ScopeSelector::from_resolved(&self.resolved, &scopes))
    }

    fn sync_rules(&self, client: &RemoteClient, path: &Path) -> Result<()> {
        let response: RulesResponse = client.post(
            "/v1/rules",
            &ScopeRequest {
                scope: self.write_selector(),
            },
        )?;
        write_rules_file(path, &response.markdown)
    }

    fn sync_rules_or_warn(&self, client: &RemoteClient) -> bool {
        let Some(path) = self.rules_md_path.as_deref() else {
            return false;
        };
        match self.sync_rules(client, path) {
            Ok(()) => true,
            Err(err) => {
                eprintln!("eling warning: failed to sync standing rules: {err}");
                false
            }
        }
    }
}

pub(crate) fn run_remote(
    config: &RemoteConfig,
    command: Commands,
    invocation: RemoteInvocation,
) -> Result<()> {
    let client = RemoteClient::new(config, COMMAND_TIMEOUT);
    match command {
        Commands::Ingest {
            role,
            session,
            occurred_at,
            verified,
            no_redact,
            stdin,
            text,
        } => {
            reject_no_redact(no_redact)?;
            let event: MemoryEvent = client.post(
                "/v1/ingest",
                &IngestRequest {
                    scope: invocation.write_selector(),
                    text: resolve_text_input(text, stdin, "text")?,
                    role,
                    session,
                    occurred_at,
                    verified,
                },
            )?;
            println!("{}", serde_json::to_string(&event)?);
            Ok(())
        }
        Commands::Remember {
            item_type,
            session,
            no_redact,
            stdin,
            json,
            content,
        } => {
            reject_no_redact(no_redact)?;
            let outcome: RememberOutcome = client.post(
                "/v1/remember",
                &RememberApiRequest {
                    scope: invocation.write_selector(),
                    content: resolve_text_input(content, stdin, "content")?,
                    item_type: item_type.into(),
                    session,
                },
            )?;
            invocation.sync_rules_or_warn(&client);
            print_remember_outcome(&outcome, json)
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
        } => {
            let request = RecallRequest {
                scope: invocation.read_selector(no_merge, all_projects, &read_scopes)?,
                query,
                author_filter,
                as_of,
                limit,
                recent,
                render: false,
            };
            let result: RecallResult = client.post("/v1/recall", &request)?;
            let focus = resolve_focus_config(full, max_assistant_turns, max_context_chars);
            print_recall_result(&request.query, result, focus, json)
        }
        Commands::Grep {
            no_merge,
            all_projects,
            read_scopes,
            case_sensitive,
            limit,
            json,
            pattern,
        } => {
            let events: Vec<MemoryEvent> = client.post(
                "/v1/grep",
                &GrepRequest {
                    scope: invocation.read_selector(no_merge, all_projects, &read_scopes)?,
                    pattern,
                    case_sensitive,
                    limit,
                },
            )?;
            print_grep_matches(&events, json)
        }
        Commands::Forget { query } => {
            let report: ForgetReport = client.post(
                "/v1/forget",
                &ForgetRequest {
                    scope: invocation.write_selector(),
                    query,
                },
            )?;
            invocation.sync_rules_or_warn(&client);
            println!("{}", serde_json::to_string(&report)?);
            Ok(())
        }
        Commands::Timeline {
            author_filter,
            no_merge,
            all_projects,
            read_scopes,
            since,
            until,
            limit,
        } => {
            let events: Vec<MemoryEvent> = client.post(
                "/v1/timeline",
                &TimelineRequest {
                    scope: invocation.read_selector(no_merge, all_projects, &read_scopes)?,
                    author_filter,
                    since,
                    until,
                    limit,
                },
            )?;
            println!("{}", serde_json::to_string_pretty(&events)?);
            Ok(())
        }
        Commands::Status {
            no_merge,
            all_projects,
            read_scopes,
            json,
        } => {
            let scopes =
                resolve_read_scopes(&invocation.resolved, no_merge, all_projects, &read_scopes)?;
            print_remote_status(&client, invocation, scopes, json)
        }
        Commands::Sleep {
            batch_limit,
            reembed,
            semantic_dedup,
            llm_fold,
            json,
        } => {
            let mut report: SleepReport = RemoteClient::new(config, SLEEP_TIMEOUT).post(
                "/v1/sleep",
                &SleepRequest {
                    scope: invocation.write_selector(),
                    batch_limit,
                    reembed,
                    semantic_dedup,
                    llm_fold,
                },
            )?;
            report.rules_synced = invocation.sync_rules_or_warn(&client);
            if json {
                println!("{}", serde_json::to_string(&report)?);
            }
            Ok(())
        }
        Commands::RulesSync => {
            let fallback = Path::new("rules/AGENTS.md");
            let target = invocation.rules_md_path.as_deref().unwrap_or(fallback);
            invocation.sync_rules(&client, target)
        }
        Commands::Hook { harness, event } => {
            let output = remote_hook(config, invocation, harness.into(), event.into())?;
            println!("{}", serde_json::to_string(&output)?);
            Ok(())
        }
        Commands::Space {
            action: SpaceCommands::Show,
        } => print_remote_space(&client, &invocation.resolved),
        Commands::Space {
            action:
                SpaceCommands::Init {
                    name,
                    project,
                    read_spaces,
                },
        } => init_space(
            invocation.cwd,
            invocation.author.as_deref(),
            &name,
            project,
            read_spaces,
        ),
        _ => Err(ElingError::InvalidInput(format!(
            "this command needs direct database access; run it on the server host with {SERVER_URL_ENV} unset"
        ))),
    }
}

fn reject_no_redact(no_redact: bool) -> Result<()> {
    if no_redact {
        return Err(ElingError::InvalidInput(
            "--no-redact is not available in remote mode; the server controls redaction"
                .to_string(),
        ));
    }
    Ok(())
}

fn remote_hook(
    config: &RemoteConfig,
    invocation: RemoteInvocation,
    harness: HookHarness,
    event: HookEventKind,
) -> Result<Value> {
    let raw = read_hook_payload()?;
    let state_dir = default_eling_dir().unwrap_or_else(|| PathBuf::from("."));
    let cursor_db_path = state_dir.join("remote-state.db");
    let mut ctx = HookContext::new(cursor_db_path.clone(), invocation.rules_md_path);
    ctx.default_space = invocation.space;
    ctx.default_author = invocation.author;
    ctx.global_config = invocation.global_config;
    run_remote_hook(
        harness,
        event,
        &raw,
        &RemoteHookCall {
            client: &RemoteClient::new(config, HOOK_TIMEOUT),
            ctx: &ctx,
            scope_override: invocation.explicit_scope.as_ref(),
            cursor_db_path: &cursor_db_path,
        },
    )
}

fn print_remote_status(
    client: &RemoteClient,
    invocation: RemoteInvocation,
    read_scopes: Vec<ScopeUri>,
    json: bool,
) -> Result<()> {
    let response: StatusResponse = client.post(
        "/v1/status",
        &ScopeRequest {
            scope: ScopeSelector::from_resolved(&invocation.resolved, &read_scopes),
        },
    )?;
    let rules_md_exists = invocation
        .rules_md_path
        .as_deref()
        .is_some_and(Path::is_file);
    let resolved = invocation.resolved;
    print_status_report(
        &StatusReport {
            server_url: Some(client.base_url().to_string()),
            db_path: response.db_path,
            db_size_bytes: response.db_size_bytes,
            rules_md_path: invocation.rules_md_path,
            rules_md_exists,
            space: resolved.space,
            project: resolved.project,
            author_id: resolved.author_id,
            write_scope: resolved.write_scope,
            read_scopes,
            workspace_config_path: resolved.workspace_config_path,
            providers: response.providers,
            active_scopes: response.active_scopes,
            database: response.database,
        },
        json,
    )
}

fn print_remote_space(client: &RemoteClient, resolved: &ResolvedContext) -> Result<()> {
    let payload = serde_json::json!({
        "server_url": client.base_url(),
        "space": resolved.space,
        "project": resolved.project,
        "write_scope": resolved.write_scope,
        "read_scopes": resolved.read_scopes,
        "author_id": resolved.author_id,
        "workspace_config_path": resolved.workspace_config_path,
    });
    println!("{}", serde_json::to_string_pretty(&payload)?);
    Ok(())
}
