mod providers;
mod retry;

use std::time::{Duration, Instant};

use ureq::Agent;

use eling::core::error::{ElingError, Result};

#[cfg(test)]
pub(crate) use retry::{backoff_ms_for_status, parse_retry_after_ms};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChatProvider {
    OpenAiCompatible,
    Gemini,
}

impl ChatProvider {
    pub(crate) fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "openai" | "openai-compatible" => Ok(Self::OpenAiCompatible),
            "gemini" => Ok(Self::Gemini),
            other => Err(ElingError::InvalidInput(format!(
                "unsupported chat provider: {other}"
            ))),
        }
    }

    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Self::OpenAiCompatible => "openai-compatible",
            Self::Gemini => "gemini",
        }
    }

    pub(crate) fn default_base_url(&self) -> &'static str {
        match self {
            Self::OpenAiCompatible => "https://api.openai.com/v1",
            Self::Gemini => "https://generativelanguage.googleapis.com/v1beta",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ChatClientConfig {
    pub(crate) provider: ChatProvider,
    pub(crate) base_url: String,
    pub(crate) model: String,
    pub(crate) api_key: Option<String>,
    pub(crate) timeout_ms: u64,
    pub(crate) temperature: f32,
    pub(crate) max_tokens: Option<u32>,
    pub(crate) thinking_level: Option<String>,
    pub(crate) max_retries: usize,
}

pub(crate) fn normalize_thinking_level(raw: Option<&str>) -> Result<Option<String>> {
    let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let lower = val.to_ascii_lowercase();
    match lower.as_str() {
        "default" => Ok(None),
        "none" | "low" | "medium" | "high" | "xhigh" | "max" => Ok(Some(lower)),
        other => Err(ElingError::InvalidInput(format!(
            "unsupported thinking level: {other} (expected none, low, medium, high, xhigh, or max)"
        ))),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TokenUsage {
    pub(crate) prompt_tokens: u64,
    pub(crate) completion_tokens: u64,
    pub(crate) total_tokens: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct ChatCompletion {
    pub(crate) content: String,
    pub(crate) usage: TokenUsage,
    pub(crate) latency_ms: u128,
}

pub(crate) trait ChatClient {
    fn complete(&self, system_prompt: &str, user_prompt: &str) -> Result<ChatCompletion>;
}

pub(crate) struct HttpChatClient {
    pub(super) config: ChatClientConfig,
    pub(super) agent: Agent,
}

impl HttpChatClient {
    pub(crate) fn new(mut config: ChatClientConfig) -> Self {
        config.base_url = config.base_url.trim().trim_end_matches('/').to_string();
        let agent_config = Agent::config_builder()
            .timeout_global(Some(Duration::from_millis(config.timeout_ms.max(1_000))))
            .http_status_as_error(false)
            .build();
        Self {
            config,
            agent: Agent::new_with_config(agent_config),
        }
    }
}

impl ChatClient for HttpChatClient {
    fn complete(&self, system_prompt: &str, user_prompt: &str) -> Result<ChatCompletion> {
        let started = Instant::now();
        let (content, usage) = match self.config.provider {
            ChatProvider::OpenAiCompatible => self.complete_openai(system_prompt, user_prompt)?,
            ChatProvider::Gemini => self.complete_gemini(system_prompt, user_prompt)?,
        };
        Ok(ChatCompletion {
            content,
            usage,
            latency_ms: started.elapsed().as_millis(),
        })
    }
}
