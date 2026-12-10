use std::collections::BTreeMap;

use crate::core::domain::ItemType;
use crate::core::error::Result;
use crate::core::governance::detect_poisoning_pattern;
use crate::sleep::heuristic::{
    classify_text_heuristically, is_salient_episodic_note, passes_admission_gate,
};

use super::{DecisionAnswer, DecisionClient, DecisionQuestion, DecisionRequest, DecisionResponse};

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
                        if item_type == ItemType::EpisodicNote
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
