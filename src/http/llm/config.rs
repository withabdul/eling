use crate::sleep::heuristic::HeuristicConsolidator;

use super::{GeminiLlm, LlmConsolidationClient, OpenAiCompatibleLlm};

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
