pub mod adapters;
pub mod tasks;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::core::error::Result;
use crate::core::governance::detect_poisoning_pattern;
use crate::sleep::heuristic::{
    classify_text_heuristically, is_salient_episodic_note, passes_admission_gate,
};

pub use adapters::{GeminiDecisionClient, HttpDecisionClient, JevDecisionClient};
pub use tasks::{
    assess_conflict, assess_event_for_sleep, filter_and_rerank_candidates, ConflictAction,
    ConflictAssessment, SleepEventAssessment,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DecisionQuestion {
    Noul {
        instructions: String,
    },
    Choice {
        instructions: String,
        options: BTreeMap<String, String>,
    },
    Score {
        instructions: String,
        levels: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionRequest {
    pub context: String,
    pub questions: BTreeMap<String, DecisionQuestion>,
}

impl DecisionRequest {
    pub fn new(context: impl Into<String>) -> Self {
        Self {
            context: context.into(),
            questions: BTreeMap::new(),
        }
    }

    pub fn with_noul(mut self, key: impl Into<String>, instructions: impl Into<String>) -> Self {
        self.questions.insert(
            key.into(),
            DecisionQuestion::Noul {
                instructions: instructions.into(),
            },
        );
        self
    }

    pub fn with_choice(
        mut self,
        key: impl Into<String>,
        instructions: impl Into<String>,
        options: BTreeMap<String, String>,
    ) -> Self {
        self.questions.insert(
            key.into(),
            DecisionQuestion::Choice {
                instructions: instructions.into(),
                options,
            },
        );
        self
    }

    pub fn with_score(
        mut self,
        key: impl Into<String>,
        instructions: impl Into<String>,
        levels: Vec<String>,
    ) -> Self {
        self.questions.insert(
            key.into(),
            DecisionQuestion::Score {
                instructions: instructions.into(),
                levels,
            },
        );
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DecisionAnswer {
    Noul {
        probability: f64,
        confidence: f64,
    },
    Choice {
        selected: String,
        probabilities: BTreeMap<String, f64>,
        confidence: f64,
    },
    Score {
        score: f64,
        probabilities: BTreeMap<String, f64>,
        confidence: f64,
    },
}

impl DecisionAnswer {
    pub fn confidence(&self) -> f64 {
        match self {
            Self::Noul { confidence, .. }
            | Self::Choice { confidence, .. }
            | Self::Score { confidence, .. } => *confidence,
        }
    }

    pub fn as_noul(&self) -> Option<(f64, f64)> {
        match self {
            Self::Noul {
                probability,
                confidence,
            } => Some((*probability, *confidence)),
            _ => None,
        }
    }

    pub fn as_choice(&self) -> Option<(&str, f64)> {
        match self {
            Self::Choice {
                selected,
                confidence,
                ..
            } => Some((selected.as_str(), *confidence)),
            _ => None,
        }
    }

    pub fn as_score(&self) -> Option<(f64, f64)> {
        match self {
            Self::Score {
                score, confidence, ..
            } => Some((*score, *confidence)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionResponse {
    pub provider: String,
    pub answers: BTreeMap<String, DecisionAnswer>,
    pub fallback_used: bool,
}

impl DecisionResponse {
    pub fn get(&self, key: &str) -> Option<&DecisionAnswer> {
        self.answers.get(key)
    }
}

pub trait DecisionClient: Send + Sync {
    fn provider_name(&self) -> &str;

    fn is_heuristic(&self) -> bool {
        false
    }

    fn evaluate(&self, request: &DecisionRequest) -> Result<DecisionResponse>;
}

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

#[derive(Debug, Default, Clone, Copy)]
pub struct HeuristicDecisionClient;

impl DecisionClient for HeuristicDecisionClient {
    fn provider_name(&self) -> &str {
        "heuristic"
    }

    fn is_heuristic(&self) -> bool {
        true
    }

    fn evaluate(&self, request: &DecisionRequest) -> Result<DecisionResponse> {
        let mut answers = BTreeMap::new();
        for (key, question) in &request.questions {
            answers.insert(
                key.clone(),
                evaluate_heuristic_question(key, question, &request.context),
            );
        }
        Ok(DecisionResponse {
            provider: "heuristic".to_string(),
            answers,
            fallback_used: false,
        })
    }
}

pub(crate) fn evaluate_heuristic_fallback(
    provider: &str,
    reason: &str,
    request: &DecisionRequest,
) -> Result<DecisionResponse> {
    eprintln!("eling warning: {provider} decision fallback to heuristic ({reason})");
    let mut response = HeuristicDecisionClient.evaluate(request)?;
    response.fallback_used = true;
    Ok(response)
}

fn evaluate_heuristic_question(
    key: &str,
    question: &DecisionQuestion,
    context: &str,
) -> DecisionAnswer {
    match question {
        DecisionQuestion::Noul { .. } => {
            let (prob, conf) = match key {
                "admit" => {
                    if passes_admission_gate(context) {
                        (0.85, 0.70)
                    } else {
                        (0.15, 0.75)
                    }
                }
                "poisoning" | "is_poisoning" => {
                    if detect_poisoning_pattern(context).is_some() {
                        (0.98, 0.95)
                    } else {
                        (0.05, 0.75)
                    }
                }
                _ => (0.50, 0.25),
            };
            DecisionAnswer::Noul {
                probability: prob,
                confidence: conf,
            }
        }
        DecisionQuestion::Choice { options, .. } => {
            let selected = match key {
                "item_type" => {
                    let lower = context.to_lowercase();
                    if !passes_admission_gate(context) {
                        "drop".to_string()
                    } else {
                        let item_type = classify_text_heuristically(&lower, false);
                        if item_type == crate::core::domain::ItemType::EpisodicNote
                            && !is_salient_episodic_note(context, false)
                        {
                            "drop".to_string()
                        } else {
                            item_type.as_str().to_string()
                        }
                    }
                }
                "conflict_action" => "contested".to_string(),
                _ => options.keys().next().cloned().unwrap_or_default(),
            };
            let mut probabilities = BTreeMap::new();
            let count = options.len().max(1);
            let remainder = if count > 1 {
                0.25 / ((count - 1) as f64)
            } else {
                0.0
            };
            for opt in options.keys() {
                probabilities.insert(opt.clone(), if *opt == selected { 0.75 } else { remainder });
            }
            DecisionAnswer::Choice {
                selected,
                probabilities,
                confidence: 0.65,
            }
        }
        DecisionQuestion::Score { levels, .. } => {
            let max_idx = levels.len().saturating_sub(1);
            let score = if key == "salience" {
                if !passes_admission_gate(context) {
                    0.0
                } else if is_salient_episodic_note(context, false) {
                    (max_idx as f64).min(2.0)
                } else {
                    1.0_f64.min(max_idx as f64)
                }
            } else {
                (max_idx as f64) / 2.0
            };
            let mut probabilities = BTreeMap::new();
            let chosen = score.round() as usize;
            for idx in 0..levels.len() {
                probabilities.insert(idx.to_string(), if idx == chosen { 0.75 } else { 0.0 });
            }
            DecisionAnswer::Score {
                score,
                probabilities,
                confidence: 0.60,
            }
        }
    }
}
