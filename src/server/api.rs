use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

use crate::core::config::{ResolvedContext, DEFAULT_AUTHOR, DEFAULT_SPACE};
use crate::core::domain::{sanitize_slug, ItemType, ScopeUri};
use crate::core::error::{ElingError, Result};
use crate::hooks::{HookEventKind, HookHarness, TranscriptEntry};
use crate::http::decision::DecisionConfig;
use crate::http::embedder::EmbedderConfig;
use crate::http::llm::LlmConfig;
use crate::store::StoreStats;

pub const MAX_RESULT_LIMIT: usize = 1_000;

const DEFAULT_SESSION: &str = "remote-session";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeSelector {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub read_scopes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
}

impl ScopeSelector {
    pub fn from_resolved(resolved: &ResolvedContext, read_scopes: &[ScopeUri]) -> Self {
        Self {
            scope_uri: Some(resolved.write_scope.as_str().to_string()),
            space: None,
            project: None,
            read_scopes: read_scopes
                .iter()
                .map(|scope| scope.as_str().to_string())
                .collect(),
            author: Some(resolved.author_id.clone()),
        }
    }

    pub fn resolve(&self) -> Result<ResolvedContext> {
        let write_scope = match self.scope_uri.as_deref() {
            Some(raw) => ScopeUri::parse(raw)?,
            None => ScopeUri::for_space(
                self.space.as_deref().unwrap_or(DEFAULT_SPACE),
                self.project.as_deref().unwrap_or("default"),
            ),
        };
        let mut read_scopes = Vec::with_capacity(self.read_scopes.len().max(1));
        for raw in &self.read_scopes {
            let scope = ScopeUri::parse(raw)?;
            if !read_scopes.contains(&scope) {
                read_scopes.push(scope);
            }
        }
        if read_scopes.is_empty() {
            read_scopes.push(write_scope.clone());
        }
        Ok(ResolvedContext {
            space: sanitize_slug(
                write_scope.space_name().unwrap_or(DEFAULT_SPACE),
                DEFAULT_SPACE,
            ),
            project: sanitize_slug(write_scope.project_name().unwrap_or("default"), "default"),
            author_id: sanitize_slug(self.author.as_deref().unwrap_or(""), DEFAULT_AUTHOR),
            workspace_config_path: None,
            write_scope,
            read_scopes,
        })
    }

    pub fn resolve_for_write(&self) -> Result<ResolvedContext> {
        let resolved = self.resolve()?;
        if resolved.write_scope.as_str().contains('*') {
            return Err(ElingError::InvalidInput(format!(
                "write scope must not contain a wildcard: {}",
                resolved.write_scope
            )));
        }
        Ok(resolved)
    }
}

fn default_session() -> String {
    DEFAULT_SESSION.to_string()
}

fn default_item_type() -> ItemType {
    ItemType::StandingRule
}

fn default_recall_limit() -> usize {
    10
}

fn default_grep_limit() -> usize {
    20
}

fn default_timeline_limit() -> usize {
    25
}

fn default_batch_limit() -> usize {
    100
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestRequest {
    #[serde(flatten)]
    pub scope: ScopeSelector,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default = "default_session")]
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurred_at: Option<String>,
    #[serde(default)]
    pub verified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RememberApiRequest {
    #[serde(flatten)]
    pub scope: ScopeSelector,
    pub content: String,
    #[serde(default = "default_item_type")]
    pub item_type: ItemType,
    #[serde(default = "default_session")]
    pub session: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecallRequest {
    #[serde(flatten)]
    pub scope: ScopeSelector,
    pub query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_filter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of: Option<String>,
    #[serde(default = "default_recall_limit")]
    pub limit: usize,
    #[serde(default)]
    pub recent: usize,
    #[serde(default)]
    pub render: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrepRequest {
    #[serde(flatten)]
    pub scope: ScopeSelector,
    pub pattern: String,
    #[serde(default)]
    pub case_sensitive: bool,
    #[serde(default = "default_grep_limit")]
    pub limit: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForgetRequest {
    #[serde(flatten)]
    pub scope: ScopeSelector,
    pub query: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineRequest {
    #[serde(flatten)]
    pub scope: ScopeSelector,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_filter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    #[serde(default = "default_timeline_limit")]
    pub limit: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScopeRequest {
    #[serde(flatten)]
    pub scope: ScopeSelector,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SleepRequest {
    #[serde(flatten)]
    pub scope: ScopeSelector,
    #[serde(default = "default_batch_limit")]
    pub batch_limit: usize,
    #[serde(default)]
    pub reembed: bool,
    #[serde(default)]
    pub semantic_dedup: bool,
    #[serde(default)]
    pub llm_fold: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookRequest {
    #[serde(flatten)]
    pub scope: ScopeSelector,
    pub harness: HookHarness,
    pub event: HookEventKind,
    #[serde(default)]
    pub payload: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transcript: Vec<TranscriptEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookResponse {
    pub output: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules_markdown: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RulesResponse {
    pub markdown: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusResponse {
    pub version: String,
    pub db_path: PathBuf,
    pub db_size_bytes: u64,
    pub providers: ProviderStatus,
    pub active_scopes: StoreStats,
    pub database: StoreStats,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderStatus {
    pub embed_provider: String,
    pub embed_model: String,
    pub embed_dims: Option<usize>,
    pub llm_provider: String,
    pub llm_model: String,
    pub decision_provider: String,
    pub decision_model: String,
    pub decision_pre_invocation_filter: bool,
}

impl ProviderStatus {
    pub fn from_env() -> Self {
        let embed = EmbedderConfig::from_env(true);
        let llm = LlmConfig::from_env();
        let decision = DecisionConfig::from_env();
        Self {
            embed_provider: embed.provider,
            embed_model: embed.model,
            embed_dims: embed.target_dims,
            llm_provider: llm.provider,
            llm_model: llm.model,
            decision_provider: decision.provider,
            decision_model: decision.model,
            decision_pre_invocation_filter: decision.pre_invocation_filter,
        }
    }
}
