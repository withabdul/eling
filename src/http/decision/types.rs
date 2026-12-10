use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::core::error::Result;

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
