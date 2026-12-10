use serde::{Deserialize, Serialize};

use eling::core::error::Result;

use super::{HttpChatClient, TokenUsage};

impl HttpChatClient {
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

    pub(super) fn complete_openai(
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

    pub(super) fn complete_gemini(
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

fn non_empty_key(key: &Option<String>) -> Option<&str> {
    key.as_deref().map(str::trim).filter(|k| !k.is_empty())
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
