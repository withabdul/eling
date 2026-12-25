use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

use crate::core::config::{load_global_config, GlobalConfig, ResolvedContext};
use crate::http::decision::DecisionConfig;

use super::transcript::TranscriptEntry;

const DEFAULT_WATERMARK_TOKENS: i64 = 15_000;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommonHookInput {
    pub conversation_id: Option<String>,
    pub workspace_paths: Option<Vec<String>>,
    pub transcript_path: Option<String>,
    pub artifact_directory_path: Option<String>,
    pub model_name: Option<String>,
    pub last_user_input: Option<String>,
    pub hook_event_name: Option<String>,
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreInvocationInput {
    #[serde(flatten)]
    pub common: CommonHookInput,
    pub invocation_num: Option<u64>,
    pub initial_num_steps: Option<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopHookInput {
    #[serde(flatten)]
    pub common: CommonHookInput,
    pub execution_num: Option<u64>,
    pub termination_reason: Option<String>,
    pub error: Option<String>,
    pub fully_idle: Option<bool>,
    pub continuation_active: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallPayload {
    pub id: Option<String>,
    pub name: Option<String>,
    pub args: Option<Value>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostToolUseInput {
    #[serde(flatten)]
    pub common: CommonHookInput,
    pub tool_call: Option<ToolCallPayload>,
    pub step_idx: Option<u64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemMessageStep {
    pub system_message: SystemMessageBody,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemMessageBody {
    pub system_message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreInvocationOutput {
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub inject_steps: Vec<SystemMessageStep>,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub termination_behavior: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopHookOutput {
    pub decision: String,
}

#[derive(Debug, Clone)]
pub struct RemoteHookInput {
    pub resolved: ResolvedContext,
    pub transcript: Vec<TranscriptEntry>,
}

#[derive(Debug, Clone)]
pub struct HookContext {
    pub db_path: PathBuf,
    pub rules_md_path: Option<PathBuf>,
    pub sleep_watermark_tokens: i64,
    pub spawn_sleep: bool,
    pub default_space: Option<String>,
    pub default_author: Option<String>,
    pub decision_filter: bool,
    pub global_config: GlobalConfig,
    pub remote: Option<RemoteHookInput>,
}

impl HookContext {
    pub fn new(db_path: PathBuf, rules_md_path: Option<PathBuf>) -> Self {
        let watermark = std::env::var("ELING_SLEEP_WATERMARK_TOKENS")
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(DEFAULT_WATERMARK_TOKENS);
        let decision_filter = DecisionConfig::from_env().pre_invocation_filter;
        Self {
            db_path,
            rules_md_path,
            sleep_watermark_tokens: watermark,
            spawn_sleep: true,
            default_space: None,
            default_author: None,
            decision_filter,
            global_config: load_global_config(None),
            remote: None,
        }
    }
}
