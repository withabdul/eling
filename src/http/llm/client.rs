use serde::{Deserialize, Serialize};
use ureq::Agent;

use crate::core::domain::{MemoryEvent, MemoryItem};
use crate::core::error::Result;
use crate::http::{build_agent, normalize_base_url};

use super::prompts::{
    build_consolidation_prompt, build_folding_prompt, fallback_heuristic, parse_or_fallback,
    sanitize_folded_summary, CONSOLIDATION_SYSTEM_PROMPT, FOLDING_SYSTEM_PROMPT,
};
use super::{ExtractedCandidate, LlmConsolidationClient};

pub struct OpenAiCompatibleLlm {
    base_url: String,
    model: String,
    api_key: String,
    agent: Agent,
}

#[derive(Serialize)]
struct OpenAiChatRequest<'a> {
    model: &'a str,
    temperature: f32,
    messages: Vec<OpenAiMessage>,
}

#[derive(Serialize)]
struct OpenAiMessage {
    role: &'static str,
    content: String,
}

#[derive(Deserialize)]
struct OpenAiChatResponse {
    choices: Vec<OpenAiChoice>,
}

#[derive(Deserialize)]
struct OpenAiChoice {
    message: OpenAiChoiceMessage,
}

#[derive(Deserialize)]
struct OpenAiChoiceMessage {
    content: String,
}

impl OpenAiCompatibleLlm {
    pub fn new(base_url: String, model: String, api_key: String, timeout_ms: u64) -> Self {
        Self {
            base_url: normalize_base_url(&base_url),
            model,
            api_key,
            agent: build_agent(timeout_ms, 1_000),
        }
    }
}

impl LlmConsolidationClient for OpenAiCompatibleLlm {
    fn extract_items(&self, events: &[MemoryEvent]) -> Result<Vec<ExtractedCandidate>> {
        if events.is_empty() {
            return Ok(Vec::new());
        }
        let prompt = build_consolidation_prompt(events);
        let url = format!("{}/chat/completions", self.base_url);
        let req_body = OpenAiChatRequest {
            model: &self.model,
            temperature: 0.0,
            messages: vec![
                OpenAiMessage {
                    role: "system",
                    content: CONSOLIDATION_SYSTEM_PROMPT.to_string(),
                },
                OpenAiMessage {
                    role: "user",
                    content: prompt,
                },
            ],
        };
        let result = self
            .agent
            .post(&url)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .send_json(&req_body);
        match result {
            Ok(mut resp) => match resp.body_mut().read_json::<OpenAiChatResponse>() {
                Ok(parsed) => {
                    let raw_text = parsed
                        .choices
                        .into_iter()
                        .next()
                        .map(|c| c.message.content)
                        .unwrap_or_default();
                    parse_or_fallback("openai", &raw_text, events)
                }
                Err(err) => {
                    fallback_heuristic("openai", &format!("response decode: {err}"), events)
                }
            },
            Err(err) => fallback_heuristic("openai", &format!("http request: {err}"), events),
        }
    }

    fn summarize_cluster(&self, day_key: &str, items: &[MemoryItem]) -> Result<Option<String>> {
        if items.len() < 2 {
            return Ok(None);
        }
        let prompt = build_folding_prompt(day_key, items);
        let url = format!("{}/chat/completions", self.base_url);
        let req_body = OpenAiChatRequest {
            model: &self.model,
            temperature: 0.0,
            messages: vec![
                OpenAiMessage {
                    role: "system",
                    content: FOLDING_SYSTEM_PROMPT.to_string(),
                },
                OpenAiMessage {
                    role: "user",
                    content: prompt,
                },
            ],
        };
        let result = self
            .agent
            .post(&url)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .send_json(&req_body);
        match result {
            Ok(mut resp) => match resp.body_mut().read_json::<OpenAiChatResponse>() {
                Ok(parsed) => {
                    let raw = parsed
                        .choices
                        .into_iter()
                        .next()
                        .map(|c| c.message.content)
                        .unwrap_or_default();
                    Ok(sanitize_folded_summary(&raw))
                }
                Err(err) => {
                    eprintln!("eling warning: openai folding fallback ({err})");
                    Ok(None)
                }
            },
            Err(err) => {
                eprintln!("eling warning: openai folding fallback ({err})");
                Ok(None)
            }
        }
    }
}

pub struct GeminiLlm {
    base_url: String,
    model: String,
    api_key: String,
    agent: Agent,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiRequest {
    contents: Vec<GeminiContent>,
    generation_config: GeminiGenerationConfig,
}

#[derive(Serialize)]
struct GeminiContent {
    role: &'static str,
    parts: Vec<GeminiPart>,
}

#[derive(Serialize)]
struct GeminiPart {
    text: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiGenerationConfig {
    temperature: f32,
    response_mime_type: &'static str,
}

#[derive(Deserialize)]
struct GeminiResponse {
    candidates: Vec<GeminiCandidate>,
}

#[derive(Deserialize)]
struct GeminiCandidate {
    content: GeminiRespContent,
}

#[derive(Deserialize)]
struct GeminiRespContent {
    parts: Vec<GeminiRespPart>,
}

#[derive(Deserialize)]
struct GeminiRespPart {
    text: String,
}

impl GeminiLlm {
    pub fn new(base_url: String, model: String, api_key: String, timeout_ms: u64) -> Self {
        Self {
            base_url: normalize_base_url(&base_url),
            model,
            api_key,
            agent: build_agent(timeout_ms, 1_000),
        }
    }
}

impl LlmConsolidationClient for GeminiLlm {
    fn extract_items(&self, events: &[MemoryEvent]) -> Result<Vec<ExtractedCandidate>> {
        if events.is_empty() {
            return Ok(Vec::new());
        }
        let prompt = format!(
            "{}\n\n{}",
            CONSOLIDATION_SYSTEM_PROMPT,
            build_consolidation_prompt(events)
        );
        let url = format!(
            "{}/models/{}:generateContent?key={}",
            self.base_url, self.model, self.api_key
        );
        let body = GeminiRequest {
            contents: vec![GeminiContent {
                role: "user",
                parts: vec![GeminiPart { text: prompt }],
            }],
            generation_config: GeminiGenerationConfig {
                temperature: 0.0,
                response_mime_type: "application/json",
            },
        };
        match self.agent.post(&url).send_json(&body) {
            Ok(mut resp) => match resp.body_mut().read_json::<GeminiResponse>() {
                Ok(parsed) => {
                    let text = parsed
                        .candidates
                        .into_iter()
                        .next()
                        .and_then(|c| c.content.parts.into_iter().next())
                        .map(|p| p.text)
                        .unwrap_or_default();
                    parse_or_fallback("gemini", &text, events)
                }
                Err(err) => {
                    fallback_heuristic("gemini", &format!("response decode: {err}"), events)
                }
            },
            Err(err) => fallback_heuristic("gemini", &format!("http request: {err}"), events),
        }
    }

    fn summarize_cluster(&self, day_key: &str, items: &[MemoryItem]) -> Result<Option<String>> {
        if items.len() < 2 {
            return Ok(None);
        }
        let prompt = format!(
            "{}\n\n{}",
            FOLDING_SYSTEM_PROMPT,
            build_folding_prompt(day_key, items)
        );
        let url = format!(
            "{}/models/{}:generateContent?key={}",
            self.base_url, self.model, self.api_key
        );
        let body = GeminiRequest {
            contents: vec![GeminiContent {
                role: "user",
                parts: vec![GeminiPart { text: prompt }],
            }],
            generation_config: GeminiGenerationConfig {
                temperature: 0.0,
                response_mime_type: "text/plain",
            },
        };
        match self.agent.post(&url).send_json(&body) {
            Ok(mut resp) => match resp.body_mut().read_json::<GeminiResponse>() {
                Ok(parsed) => {
                    let raw = parsed
                        .candidates
                        .into_iter()
                        .next()
                        .and_then(|c| c.content.parts.into_iter().next())
                        .map(|p| p.text)
                        .unwrap_or_default();
                    Ok(sanitize_folded_summary(&raw))
                }
                Err(err) => {
                    eprintln!("eling warning: gemini folding fallback ({err})");
                    Ok(None)
                }
            },
            Err(err) => {
                eprintln!("eling warning: gemini folding fallback ({err})");
                Ok(None)
            }
        }
    }
}
