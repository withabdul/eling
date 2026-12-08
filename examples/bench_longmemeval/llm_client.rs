use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use ureq::Agent;

use eling::core::error::{ElingError, Result};

use crate::dataset::truncate_utf8;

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
    config: ChatClientConfig,
    agent: Agent,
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

    fn post_with_retry<B: Serialize>(
        &self,
        url: &str,
        auth_header: Option<(&str, String)>,
        body: &B,
    ) -> Result<String> {
        let mut last_err = String::new();
        for attempt in 0..=self.config.max_retries {
            let mut req = self.agent.post(url);
            if let Some((name, ref val)) = auth_header {
                req = req.header(name, val);
            }
            let (status_opt, retry_after_opt) = match req.send_json(body) {
                Ok(mut resp) => {
                    let status = resp.status().as_u16();
                    let retry_after = resp
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| parse_retry_after_ms(Some(s)));
                    let text = resp.body_mut().read_to_string().map_err(|e| {
                        ElingError::Http(format!("failed reading response body: {e}"))
                    })?;
                    if (200..300).contains(&status) {
                        return Ok(text);
                    }
                    let snippet = truncate_utf8(text.trim(), 300);
                    let msg = format!(
                        "{} HTTP {} from {}: {}",
                        self.config.provider.as_str(),
                        status,
                        url,
                        snippet
                    );
                    if !is_retryable_status(status) {
                        return Err(ElingError::Http(msg));
                    }
                    last_err = msg;
                    (Some(status), retry_after)
                }
                Err(err) => {
                    last_err = format!("{} transport error: {err}", self.config.provider.as_str());
                    (None, None)
                }
            };
            if attempt < self.config.max_retries {
                let sleep_ms = backoff_ms_for_status(
                    status_opt,
                    attempt,
                    retry_after_opt,
                    clock_jitter_ms(attempt),
                );
                eprintln!(
                    "[llm retry {}/{}] {} (sleeping {}ms)",
                    attempt + 1,
                    self.config.max_retries,
                    last_err,
                    sleep_ms
                );
                std::thread::sleep(Duration::from_millis(sleep_ms));
            }
        }
        Err(ElingError::Http(last_err))
    }

    pub(crate) fn build_openai_request<'a>(
        &'a self,
        system_prompt: &'a str,
        user_prompt: &'a str,
    ) -> OpenAiRequest<'a> {
        OpenAiRequest {
            model: &self.config.model,
            temperature: self.config.temperature,
            max_tokens: self.config.max_tokens,
            reasoning_effort: self.config.thinking_level.as_deref(),
            messages: vec![
                OpenAiMessage {
                    role: "system",
                    content: system_prompt,
                },
                OpenAiMessage {
                    role: "user",
                    content: user_prompt,
                },
            ],
        }
    }

    fn complete_openai(
        &self,
        system_prompt: &str,
        user_prompt: &str,
    ) -> Result<(String, TokenUsage)> {
        let url = format!("{}/chat/completions", self.config.base_url);
        let auth =
            non_empty_key(&self.config.api_key).map(|k| ("Authorization", format!("Bearer {k}")));
        let req_body = self.build_openai_request(system_prompt, user_prompt);
        let raw = self.post_with_retry(&url, auth, &req_body)?;
        let parsed: OpenAiResponse = serde_json::from_str(&raw)?;
        let content = parsed
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .unwrap_or_default();
        let usage = parsed.usage.unwrap_or_default();
        Ok((
            content,
            TokenUsage {
                prompt_tokens: usage.prompt_tokens,
                completion_tokens: usage.completion_tokens,
                total_tokens: usage.total_tokens,
            },
        ))
    }

    pub(crate) fn build_gemini_request<'a>(
        &'a self,
        system_prompt: &'a str,
        user_prompt: &'a str,
    ) -> GeminiRequest<'a> {
        GeminiRequest {
            system_instruction: GeminiInstruction {
                parts: vec![GeminiTextPart {
                    text: system_prompt,
                }],
            },
            contents: vec![GeminiContent {
                role: "user",
                parts: vec![GeminiTextPart { text: user_prompt }],
            }],
            generation_config: GeminiGenerationConfig {
                temperature: self.config.temperature,
                max_output_tokens: self.config.max_tokens,
                thinking_config: self.config.thinking_level.as_deref().map(|lvl| {
                    GeminiThinkingConfig {
                        thinking_level: lvl,
                    }
                }),
            },
        }
    }

    fn complete_gemini(
        &self,
        system_prompt: &str,
        user_prompt: &str,
    ) -> Result<(String, TokenUsage)> {
        let url = format!(
            "{}/models/{}:generateContent",
            self.config.base_url, self.config.model
        );
        let auth = non_empty_key(&self.config.api_key).map(|k| ("x-goog-api-key", k.to_string()));
        let req_body = self.build_gemini_request(system_prompt, user_prompt);
        let raw = self.post_with_retry(&url, auth, &req_body)?;
        let parsed: GeminiResponse = serde_json::from_str(&raw)?;
        let mut content = String::new();
        if let Some(candidate) = parsed.candidates.into_iter().next() {
            if let Some(resp_content) = candidate.content {
                for part in resp_content.parts {
                    if part.thought == Some(true) {
                        continue;
                    }
                    if let Some(text) = part.text {
                        content.push_str(&text);
                    }
                }
            }
        }
        let meta = parsed.usage_metadata.unwrap_or_default();
        Ok((
            content,
            TokenUsage {
                prompt_tokens: meta.prompt_token_count,
                completion_tokens: meta
                    .candidates_token_count
                    .saturating_add(meta.thoughts_token_count),
                total_tokens: meta.total_token_count,
            },
        ))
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

fn non_empty_key(key: &Option<String>) -> Option<&str> {
    key.as_deref().map(str::trim).filter(|k| !k.is_empty())
}

fn is_retryable_status(status: u16) -> bool {
    matches!(status, 408 | 429 | 500 | 502 | 503 | 504)
}

pub(crate) fn parse_retry_after_ms(header: Option<&str>) -> Option<u64> {
    let trimmed = header.map(str::trim).filter(|s| !s.is_empty())?;
    if let Ok(secs) = trimmed.parse::<u64>() {
        return Some(secs.saturating_mul(1_000).clamp(500, 120_000));
    }
    let secs_f = trimmed.parse::<f64>().ok()?;
    if !secs_f.is_finite() || secs_f < 0.0 {
        return None;
    }
    let ms = (secs_f * 1_000.0).ceil() as u64;
    Some(ms.clamp(500, 120_000))
}

pub(crate) fn backoff_ms_for_status(
    status: Option<u16>,
    attempt: usize,
    retry_after_ms: Option<u64>,
    jitter_ms: u64,
) -> u64 {
    if status == Some(429) {
        let base = retry_after_ms.unwrap_or_else(|| {
            let factor = 1u64.checked_shl(attempt.min(6) as u32).unwrap_or(64);
            2_000u64.saturating_mul(factor).min(60_000)
        });
        return base.saturating_add(jitter_ms.min(1_500)).min(120_000);
    }
    backoff_ms(attempt).saturating_add(jitter_ms.min(500))
}

fn clock_jitter_ms(attempt: usize) -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    let mix = nanos ^ (attempt as u64).saturating_add(1).saturating_mul(313);
    mix % 1_000
}

fn backoff_ms(attempt: usize) -> u64 {
    let factor = 1u64.checked_shl(attempt.min(10) as u32).unwrap_or(u64::MAX);
    1_000u64.saturating_mul(factor).min(30_000)
}

#[derive(Serialize)]
pub(crate) struct OpenAiRequest<'a> {
    model: &'a str,
    temperature: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<&'a str>,
    messages: Vec<OpenAiMessage<'a>>,
}

#[derive(Serialize)]
struct OpenAiMessage<'a> {
    role: &'static str,
    content: &'a str,
}

#[derive(Deserialize)]
struct OpenAiResponse {
    #[serde(default)]
    choices: Vec<OpenAiChoice>,
    #[serde(default)]
    usage: Option<OpenAiUsage>,
}

#[derive(Deserialize)]
struct OpenAiChoice {
    message: OpenAiChoiceMessage,
}

#[derive(Deserialize)]
struct OpenAiChoiceMessage {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Deserialize, Default)]
struct OpenAiUsage {
    #[serde(default)]
    prompt_tokens: u64,
    #[serde(default)]
    completion_tokens: u64,
    #[serde(default)]
    total_tokens: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GeminiRequest<'a> {
    system_instruction: GeminiInstruction<'a>,
    contents: Vec<GeminiContent<'a>>,
    generation_config: GeminiGenerationConfig<'a>,
}

#[derive(Serialize)]
struct GeminiInstruction<'a> {
    parts: Vec<GeminiTextPart<'a>>,
}

#[derive(Serialize)]
struct GeminiContent<'a> {
    role: &'static str,
    parts: Vec<GeminiTextPart<'a>>,
}

#[derive(Serialize)]
struct GeminiTextPart<'a> {
    text: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiThinkingConfig<'a> {
    thinking_level: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiGenerationConfig<'a> {
    temperature: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_output_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking_config: Option<GeminiThinkingConfig<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiResponse {
    #[serde(default)]
    candidates: Vec<GeminiCandidate>,
    #[serde(default)]
    usage_metadata: Option<GeminiUsageMetadata>,
}

#[derive(Deserialize, Default)]
struct GeminiCandidate {
    #[serde(default)]
    content: Option<GeminiRespContent>,
}

#[derive(Deserialize, Default)]
struct GeminiRespContent {
    #[serde(default)]
    parts: Vec<GeminiRespPart>,
}

#[derive(Deserialize)]
struct GeminiRespPart {
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    thought: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct GeminiUsageMetadata {
    #[serde(default)]
    prompt_token_count: u64,
    #[serde(default)]
    candidates_token_count: u64,
    #[serde(default)]
    thoughts_token_count: u64,
    #[serde(default)]
    total_token_count: u64,
}
