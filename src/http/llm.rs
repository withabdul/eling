use serde::{Deserialize, Serialize};
use ureq::Agent;

use crate::core::domain::{ItemType, MemoryEvent, MemoryItem};
use crate::core::error::{ElingError, Result};
use crate::core::governance::detect_poisoning_pattern;
use crate::http::{build_agent, normalize_base_url};
use crate::sleep::heuristic::HeuristicConsolidator;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractedCandidate {
    pub item_type: ItemType,
    pub content: String,
    pub source_event_ids: Vec<String>,
    pub valid_from: Option<String>,
    pub supersedes_hint: Option<String>,
    pub confidence: f64,
    #[serde(default)]
    pub entities: Vec<(String, String)>,
}

pub trait LlmConsolidationClient: Send + Sync {
    fn extract_items(&self, events: &[MemoryEvent]) -> Result<Vec<ExtractedCandidate>>;

    fn summarize_cluster(&self, day_key: &str, items: &[MemoryItem]) -> Result<Option<String>> {
        let _ = (day_key, items);
        Ok(None)
    }
}

#[derive(Debug, Clone)]
pub struct LlmConfig {
    pub provider: String,
    pub model: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub timeout_ms: u64,
}

impl LlmConfig {
    pub fn from_env() -> Self {
        let provider = std::env::var("ELING_LLM_PROVIDER")
            .unwrap_or_else(|_| "heuristic".to_string())
            .to_lowercase();
        let default_model = match provider.as_str() {
            "gemini" => "gemini-2.5-flash-lite".to_string(),
            _ => "gpt-4o-mini".to_string(),
        };
        let model = std::env::var("ELING_LLM_MODEL").unwrap_or(default_model);
        let default_url = match provider.as_str() {
            "gemini" => "https://generativelanguage.googleapis.com/v1beta".to_string(),
            _ => "https://api.openai.com/v1".to_string(),
        };
        let base_url = std::env::var("ELING_LLM_URL").unwrap_or(default_url);
        let api_key = std::env::var("ELING_LLM_API_KEY")
            .ok()
            .or_else(|| std::env::var("GEMINI_API_KEY").ok())
            .or_else(|| std::env::var("OPENAI_API_KEY").ok());
        let timeout_ms = std::env::var("ELING_LLM_TIMEOUT_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(20_000);
        Self {
            provider,
            model,
            base_url,
            api_key,
            timeout_ms,
        }
    }

    pub fn build(&self) -> Box<dyn LlmConsolidationClient> {
        match (self.provider.as_str(), self.api_key.clone()) {
            ("openai" | "openai-compatible", Some(key)) if !key.trim().is_empty() => {
                Box::new(OpenAiCompatibleLlm::new(
                    self.base_url.clone(),
                    self.model.clone(),
                    key,
                    self.timeout_ms,
                ))
            }
            ("gemini", Some(key)) if !key.trim().is_empty() => Box::new(GeminiLlm::new(
                self.base_url.clone(),
                self.model.clone(),
                key,
                self.timeout_ms,
            )),
            ("openai" | "openai-compatible" | "gemini", _) => {
                eprintln!(
                    "eling warning: ELING_LLM_PROVIDER='{}' configured without API key, falling back to heuristic",
                    self.provider
                );
                Box::new(HeuristicConsolidator)
            }
            _ => Box::new(HeuristicConsolidator),
        }
    }
}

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

fn parse_or_fallback(
    provider: &str,
    raw_text: &str,
    events: &[MemoryEvent],
) -> Result<Vec<ExtractedCandidate>> {
    match parse_llm_candidates(raw_text) {
        Ok(candidates) => Ok(candidates),
        Err(err) => fallback_heuristic(provider, &format!("candidate parse: {err}"), events),
    }
}

fn fallback_heuristic(
    provider: &str,
    reason: &str,
    events: &[MemoryEvent],
) -> Result<Vec<ExtractedCandidate>> {
    eprintln!("eling warning: {provider} consolidation fallback to heuristic ({reason})");
    HeuristicConsolidator.extract_items(events)
}

const CONSOLIDATION_SYSTEM_PROMPT: &str = "\
You are Eling's off-path memory consolidator. Convert raw conversation events into a JSON array of memory items.
Each object must contain:
- item_type: one of \"standing_rule\", \"preference\", \"episodic_note\", \"semantic_fact\", \"procedural_skill\"
- content: concise standalone statement with relative dates converted to ISO-8601 dates
- source_event_ids: array of exact event id strings supporting this item
- valid_from: ISO-8601 timestamp from the source event
- supersedes_hint: optional string describing the older fact/rule this replaces, or null
- confidence: number between 0.0 and 1.0
- entities: array of [name, type] pairs
Return ONLY a valid JSON array. Ignore chitchat. Only emit procedural_skill for tool_verified or user_confirmed events.";

fn build_consolidation_prompt(events: &[MemoryEvent]) -> String {
    let mut out = String::from("Events:\n");
    for e in events {
        out.push_str(&format!(
            "- id={} | time={} | author={} | verification={} | text={}\n",
            e.id,
            e.occurred_at,
            e.author_id,
            e.verification_status.as_str(),
            e.content_raw.replace('\n', " ")
        ));
    }
    out
}

const FOLDING_SYSTEM_PROMPT: &str = "\
You are Eling's memory curator. Combine the related episodic notes from the same day into one concise standalone summary.
Preserve all ISO-8601 dates, technical names, file paths, versions, and concrete decisions.
Return plain text only (no markdown fences, no bullet list, max 520 characters).";

fn build_folding_prompt(day_key: &str, items: &[MemoryItem]) -> String {
    let mut out = format!("Day: {day_key}\nNotes:\n");
    for item in items {
        out.push_str(&format!(
            "- [{} | {}] {}\n",
            item.valid_from,
            item.author_id,
            item.content.replace('\n', " ")
        ));
    }
    out
}

fn sanitize_folded_summary(raw: &str) -> Option<String> {
    let compact = raw
        .trim()
        .trim_matches('"')
        .replace(['\r', '\n'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if compact.len() < 12 || detect_poisoning_pattern(&compact).is_some() {
        return None;
    }
    Some(compact)
}

pub fn parse_llm_candidates(raw: &str) -> Result<Vec<ExtractedCandidate>> {
    let trimmed = raw.trim();
    let json_slice = match (trimmed.find('['), trimmed.rfind(']')) {
        (Some(start), Some(end)) if start <= end => &trimmed[start..=end],
        _ => trimmed,
    };
    serde_json::from_str::<Vec<ExtractedCandidate>>(json_slice)
        .map_err(|e| ElingError::Consolidation(e.to_string()))
}
