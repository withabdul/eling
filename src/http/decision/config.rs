use super::{
    DecisionClient, GeminiDecisionClient, HeuristicDecisionClient, HttpDecisionClient,
    JevDecisionClient,
};

#[derive(Debug, Clone)]
pub struct DecisionConfig {
    pub provider: String,
    pub model: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub timeout_ms: u64,
    pub pre_invocation_filter: bool,
}

impl DecisionConfig {
    pub fn from_env() -> Self {
        let provider = std::env::var("ELING_DECISION_PROVIDER")
            .unwrap_or_else(|_| "heuristic".to_string())
            .trim()
            .to_lowercase();
        let default_model = match provider.as_str() {
            "gemini" => "gemini-decision-1",
            "jev" => "jev-latest",
            "http" => "default",
            _ => "heuristic",
        }
        .to_string();
        let model = std::env::var("ELING_DECISION_MODEL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or(default_model);
        let default_url = match provider.as_str() {
            "gemini" => "https://generativelanguage.googleapis.com/v1beta",
            "jev" => "https://jevtypesafeai.com/api/v1",
            _ => "",
        }
        .to_string();
        let base_url = std::env::var("ELING_DECISION_URL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or(default_url);
        let api_key = std::env::var("ELING_DECISION_API_KEY")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| match provider.as_str() {
                "gemini" => std::env::var("GEMINI_API_KEY")
                    .ok()
                    .filter(|v| !v.trim().is_empty()),
                "jev" => std::env::var("JEV_API_KEY")
                    .ok()
                    .filter(|v| !v.trim().is_empty()),
                _ => None,
            });
        let timeout_ms = std::env::var("ELING_DECISION_TIMEOUT_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(5_000);
        let pre_invocation_filter = parse_env_bool("ELING_DECISION_PREINVOCATION_FILTER");
        Self {
            provider,
            model,
            base_url,
            api_key,
            timeout_ms,
            pre_invocation_filter,
        }
    }

    pub fn build(&self) -> Box<dyn DecisionClient> {
        match (self.provider.as_str(), self.api_key.clone()) {
            ("gemini", Some(key)) if !key.trim().is_empty() => Box::new(GeminiDecisionClient::new(
                self.base_url.clone(),
                self.model.clone(),
                key,
                self.timeout_ms,
            )),
            ("jev", Some(key)) if !key.trim().is_empty() => Box::new(JevDecisionClient::new(
                self.base_url.clone(),
                self.model.clone(),
                key,
                self.timeout_ms,
            )),
            ("http", api_key) if !self.base_url.trim().is_empty() => {
                Box::new(HttpDecisionClient::new(
                    self.base_url.clone(),
                    self.model.clone(),
                    api_key,
                    self.timeout_ms,
                ))
            }
            ("gemini" | "jev", _) => {
                eprintln!(
                    "eling warning: ELING_DECISION_PROVIDER='{}' configured without API key, falling back to heuristic",
                    self.provider
                );
                Box::new(HeuristicDecisionClient)
            }
            ("http", _) => {
                eprintln!(
                    "eling warning: ELING_DECISION_PROVIDER='http' configured without ELING_DECISION_URL, falling back to heuristic"
                );
                Box::new(HeuristicDecisionClient)
            }
            _ => Box::new(HeuristicDecisionClient),
        }
    }
}

pub fn parse_env_bool(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .map(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}
