use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

use eling::core::domain::ItemType;
use eling::hooks::{HookEventKind, HookHarness};
use eling::server::DEFAULT_BIND;

use super::embed::EmbedCommands;
use super::integrations::IntegrationsCommands;
use super::review::ReviewCommands;

#[derive(Debug, Parser)]
#[command(
    name = "eling",
    version,
    about = "Local-first centralized AI memory engine with spaces and provenance",
    after_help = "Set ELING_SERVER_URL and ELING_SERVER_TOKEN to use a shared `eling serve` instance."
)]
pub(crate) struct Cli {
    #[arg(long, env = "ELING_DB_PATH", global = true)]
    pub(crate) db: Option<PathBuf>,

    #[arg(long, env = "ELING_RULES_PATH", global = true)]
    pub(crate) rules_md: Option<PathBuf>,

    #[arg(long, env = "ELING_SCOPE_URI", global = true)]
    pub(crate) scope: Option<String>,

    #[arg(long, env = "ELING_SPACE", global = true)]
    pub(crate) space: Option<String>,

    #[arg(
        long,
        global = true,
        help = "Provenance author identifier [env: ELING_AUTHOR]"
    )]
    pub(crate) author: Option<String>,

    #[command(subcommand)]
    pub(crate) command: Commands,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Commands {
    Ingest {
        #[arg(long)]
        role: Option<String>,
        #[arg(long, default_value = "cli-session")]
        session: String,
        #[arg(long)]
        occurred_at: Option<String>,
        #[arg(long)]
        verified: bool,
        #[arg(long)]
        no_redact: bool,
        #[arg(long)]
        stdin: bool,
        text: Option<String>,
    },
    Remember {
        #[arg(long, value_enum, default_value_t = RememberItemTypeArg::StandingRule)]
        item_type: RememberItemTypeArg,
        #[arg(long, default_value = "cli-session")]
        session: String,
        #[arg(long)]
        no_redact: bool,
        #[arg(long)]
        stdin: bool,
        #[arg(long)]
        json: bool,
        content: Option<String>,
    },
    Recall {
        #[arg(long)]
        author_filter: Option<String>,
        #[arg(long)]
        no_merge: bool,
        #[arg(long)]
        all_projects: bool,
        #[arg(long = "read-scope")]
        read_scopes: Vec<String>,
        #[arg(long)]
        as_of: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
        #[arg(long, default_value_t = 3)]
        recent: usize,
        #[arg(long, alias = "no-focus")]
        full: bool,
        #[arg(long)]
        max_assistant_turns: Option<usize>,
        #[arg(long)]
        max_context_chars: Option<usize>,
        #[arg(long)]
        json: bool,
        query: String,
    },
    Grep {
        #[arg(long)]
        no_merge: bool,
        #[arg(long)]
        all_projects: bool,
        #[arg(long = "read-scope")]
        read_scopes: Vec<String>,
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
    #[command(about = "Scan and redact secrets stored in memory.db (dry-run by default)")]
    Redact {
        #[arg(long, conflicts_with = "dry_run")]
        apply: bool,
        #[arg(long, conflicts_with = "apply")]
        dry_run: bool,
        #[arg(long)]
        all_scopes: bool,
        #[arg(long)]
        no_merge: bool,
        #[arg(long)]
        all_projects: bool,
        #[arg(long = "read-scope")]
        read_scopes: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    Timeline {
        #[arg(long)]
        author_filter: Option<String>,
        #[arg(long)]
        no_merge: bool,
        #[arg(long)]
        all_projects: bool,
        #[arg(long = "read-scope")]
        read_scopes: Vec<String>,
        #[arg(long)]
        since: Option<String>,
        #[arg(long)]
        until: Option<String>,
        #[arg(long, default_value_t = 25)]
        limit: usize,
    },
    Status {
        #[arg(long)]
        no_merge: bool,
        #[arg(long)]
        all_projects: bool,
        #[arg(long = "read-scope")]
        read_scopes: Vec<String>,
        #[arg(long)]
        json: bool,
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
        #[arg(long)]
        all_projects: bool,
        #[arg(long = "read-scope")]
        read_scopes: Vec<String>,
        #[arg(long, default_value_t = 25)]
        limit: usize,
    },
    Hook {
        #[arg(long, value_enum, default_value_t = HookHarnessArg::Antigravity)]
        harness: HookHarnessArg,
        #[arg(value_enum)]
        event: HookEventArg,
    },
    #[command(
        visible_alias = "embedding",
        about = "Install, inspect, or uninstall embedding provider configuration"
    )]
    Embed {
        #[command(subcommand)]
        action: EmbedCommands,
    },
    #[command(
        visible_alias = "integration",
        about = "Install, inspect, or uninstall coding-agent harness integrations"
    )]
    Integrations {
        #[command(subcommand)]
        action: IntegrationsCommands,
    },
    #[command(
        visible_alias = "upgrade",
        about = "Check for and install prebuilt eling CLI updates from GitHub Releases"
    )]
    Update {
        #[arg(long)]
        check: bool,
        #[arg(long = "version")]
        target_version: Option<String>,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        json: bool,
        #[arg(long, env = "ELING_REPO")]
        repo: Option<String>,
    },
    #[command(about = "Serve this memory database over HTTP for remote CLI clients and hooks")]
    Serve {
        #[arg(long, env = "ELING_SERVER_BIND", default_value = DEFAULT_BIND)]
        bind: String,
        #[arg(
            long,
            env = "ELING_SERVER_TOKEN",
            hide_env_values = true,
            help = "Bearer token that clients must send (prefer the environment variable)"
        )]
        token: Option<String>,
    },
    #[command(
        about = "[DEPRECATED] Run legacy stdio MCP server (prefer CLI + hooks + eling skill)"
    )]
    Mcp,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum RememberItemTypeArg {
    #[value(name = "standing_rule", alias = "standing-rule")]
    StandingRule,
    #[value(name = "preference")]
    Preference,
    #[value(name = "semantic_fact", alias = "semantic-fact")]
    SemanticFact,
}

impl From<RememberItemTypeArg> for ItemType {
    fn from(value: RememberItemTypeArg) -> Self {
        match value {
            RememberItemTypeArg::StandingRule => Self::StandingRule,
            RememberItemTypeArg::Preference => Self::Preference,
            RememberItemTypeArg::SemanticFact => Self::SemanticFact,
        }
    }
}

#[derive(Debug, Subcommand)]
pub(crate) enum SpaceCommands {
    Show,
    List,
    Init {
        name: String,
        #[arg(long)]
        project: Option<String>,
        #[arg(long = "read-space")]
        read_spaces: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum HookHarnessArg {
    Antigravity,
    Codex,
    Cursor,
    Hermes,
}

impl From<HookHarnessArg> for HookHarness {
    fn from(value: HookHarnessArg) -> Self {
        match value {
            HookHarnessArg::Antigravity => Self::Antigravity,
            HookHarnessArg::Codex => Self::Codex,
            HookHarnessArg::Cursor => Self::Cursor,
            HookHarnessArg::Hermes => Self::Hermes,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum HookEventArg {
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
