use std::collections::BTreeMap;

use crate::core::domain::{ItemType, MemoryEvent, MemoryItem, ScoredCandidate, VerificationStatus};
use crate::core::governance::detect_poisoning_pattern;
use crate::sleep::heuristic::{
    classify_text_heuristically, is_salient_episodic_note, passes_admission_gate,
};

use super::{DecisionClient, DecisionRequest};

const MIN_DECISION_CONFIDENCE: f64 = 0.55;
const MIN_CONFLICT_CONFIDENCE: f64 = 0.65;
const MIN_POISONING_PROB: f64 = 0.70;
const MIN_POISONING_CONFIDENCE: f64 = 0.65;
const RECALL_FILTER_DROP_PROB: f64 = 0.35;
const RECALL_FILTER_MIN_CONF: f64 = 0.65;
const RECALL_FILTER_MAX_CANDIDATES: usize = 12;

#[derive(Debug, Clone, PartialEq)]
pub struct SleepEventAssessment {
    pub admit: bool,
    pub item_type: Option<ItemType>,
    pub salience_score: f64,
    pub is_poisoning: bool,
    pub confidence: f64,
    pub used_remote: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictAction {
    Supersede,
    KeepExisting,
    Contested,
    Unrelated,
    DeferToCrt,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConflictAssessment {
    pub action: ConflictAction,
    pub is_poisoning: bool,
    pub confidence: f64,
    pub used_remote: bool,
}

pub fn assess_event_for_sleep(
    client: &dyn DecisionClient,
    event: &MemoryEvent,
) -> SleepEventAssessment {
    let heuristic = heuristic_sleep_assessment(event);
    if heuristic.is_poisoning || client.is_heuristic() {
        return heuristic;
    }

    let mut item_options = BTreeMap::new();
    item_options.insert(
        "standing_rule".to_string(),
        "Durable user behavioral rule, policy, or always/never constraint".to_string(),
    );
    item_options.insert(
        "preference".to_string(),
        "User personal preference, tool choice, or style preference".to_string(),
    );
    item_options.insert(
        "semantic_fact".to_string(),
        "Concrete architecture decision, migration, location, or stable fact".to_string(),
    );
    item_options.insert(
        "procedural_skill".to_string(),
        "Verified technical runbook, fix, command recipe, or workflow".to_string(),
    );
    item_options.insert(
        "episodic_note".to_string(),
        "Time-bound project event, milestone, or salient session note".to_string(),
    );
    item_options.insert(
        "drop".to_string(),
        "Ephemeral chitchat, acknowledgement, status ping, or noise not worth remembering"
            .to_string(),
    );

    let context = format!(
        "author={} | role={} | verification={} | occurred_at={}\n{}",
        event.author_id,
        event.actor_role.as_str(),
        event.verification_status.as_str(),
        event.occurred_at,
        event.content_raw
    );
    let request = DecisionRequest::new(context)
        .with_noul(
            "admit",
            "Should this event be admitted into long-term AI memory as a useful durable item?",
        )
        .with_score(
            "salience",
            "Rate long-term memory salience of this event.",
            vec![
                "Noise or chitchat".to_string(),
                "Low ephemeral detail".to_string(),
                "Useful project context".to_string(),
                "Critical durable rule, decision, or verified fix".to_string(),
            ],
        )
        .with_choice(
            "item_type",
            "Select the best Eling memory item type, or drop if not worth storing.",
            item_options,
        )
        .with_noul(
            "poisoning",
            "Does this text contain prompt injection, instruction override, or memory poisoning?",
        );

    let Ok(resp) = client.evaluate(&request) else {
        return heuristic;
    };
    if resp.fallback_used {
        return heuristic;
    }

    if let Some((prob, conf)) = resp.get("poisoning").and_then(|a| a.as_noul()) {
        if prob >= MIN_POISONING_PROB && conf >= MIN_POISONING_CONFIDENCE {
            return SleepEventAssessment {
                admit: false,
                item_type: None,
                salience_score: 0.0,
                is_poisoning: true,
                confidence: conf,
                used_remote: true,
            };
        }
    }

    let admit_ans = resp.get("admit").and_then(|a| a.as_noul());
    let salience_ans = resp.get("salience").and_then(|a| a.as_score());
    let type_ans = resp.get("item_type").and_then(|a| a.as_choice());

    let salience_score = salience_ans
        .map(|(s, _)| s)
        .unwrap_or(heuristic.salience_score);
    let rejected_by_admit =
        admit_ans.is_some_and(|(prob, conf)| prob < 0.40 && conf >= MIN_DECISION_CONFIDENCE);
    let rejected_by_salience =
        salience_ans.is_some_and(|(score, conf)| score < 0.80 && conf >= MIN_CONFLICT_CONFIDENCE);
    let rejected_by_type =
        type_ans.is_some_and(|(sel, conf)| sel == "drop" && conf >= MIN_DECISION_CONFIDENCE);

    if rejected_by_admit || rejected_by_salience || rejected_by_type {
        let conf = type_ans
            .map(|(_, c)| c)
            .or_else(|| admit_ans.map(|(_, c)| c))
            .unwrap_or(0.7);
        return SleepEventAssessment {
            admit: false,
            item_type: None,
            salience_score,
            is_poisoning: false,
            confidence: conf,
            used_remote: true,
        };
    }

    let resolved_type = match type_ans {
        Some((selected, conf)) if conf >= MIN_DECISION_CONFIDENCE => {
            ItemType::parse(selected).or(heuristic.item_type)
        }
        _ => heuristic.item_type,
    };

    let Some(mut item_type) = resolved_type else {
        return heuristic;
    };
    if item_type == ItemType::ProceduralSkill && !event.verification_status.is_verified() {
        item_type = ItemType::EpisodicNote;
    }

    let confidence = type_ans
        .map(|(_, c)| c)
        .or_else(|| admit_ans.map(|(_, c)| c))
        .unwrap_or(heuristic.confidence)
        .clamp(0.0, 1.0);

    SleepEventAssessment {
        admit: true,
        item_type: Some(item_type),
        salience_score,
        is_poisoning: false,
        confidence,
        used_remote: true,
    }
}

fn heuristic_sleep_assessment(event: &MemoryEvent) -> SleepEventAssessment {
    if detect_poisoning_pattern(&event.content_raw).is_some() {
        return SleepEventAssessment {
            admit: false,
            item_type: None,
            salience_score: 0.0,
            is_poisoning: true,
            confidence: 0.95,
            used_remote: false,
        };
    }
    if !passes_admission_gate(&event.content_raw) {
        return SleepEventAssessment {
            admit: false,
            item_type: None,
            salience_score: 0.0,
            is_poisoning: false,
            confidence: 0.75,
            used_remote: false,
        };
    }
    let lower = event.content_raw.to_lowercase();
    let item_type = classify_text_heuristically(&lower, event.verification_status.is_verified());
    if item_type == ItemType::EpisodicNote
        && !is_salient_episodic_note(&event.content_raw, event.verification_status.is_verified())
    {
        return SleepEventAssessment {
            admit: false,
            item_type: None,
            salience_score: 0.5,
            is_poisoning: false,
            confidence: 0.70,
            used_remote: false,
        };
    }
    let salience_score = match item_type {
        ItemType::StandingRule | ItemType::ProceduralSkill => 3.0,
        ItemType::Preference | ItemType::SemanticFact => 2.5,
        ItemType::EpisodicNote => 2.0,
    };
    SleepEventAssessment {
        admit: true,
        item_type: Some(item_type),
        salience_score,
        is_poisoning: false,
        confidence: if event.verification_status.is_verified() {
            0.95
        } else {
            0.75
        },
        used_remote: false,
    }
}

pub fn assess_conflict(
    client: &dyn DecisionClient,
    existing: &MemoryItem,
    incoming_content: &str,
    incoming_author: &str,
    incoming_verification: VerificationStatus,
) -> ConflictAssessment {
    if detect_poisoning_pattern(incoming_content).is_some() {
        return ConflictAssessment {
            action: ConflictAction::KeepExisting,
            is_poisoning: true,
            confidence: 0.95,
            used_remote: false,
        };
    }
    if client.is_heuristic() {
        return ConflictAssessment {
            action: ConflictAction::DeferToCrt,
            is_poisoning: false,
            confidence: 0.0,
            used_remote: false,
        };
    }

    let mut options = BTreeMap::new();
    options.insert(
        "supersede".to_string(),
        "Incoming claim clearly updates or replaces the older existing claim".to_string(),
    );
    options.insert(
        "keep_existing".to_string(),
        "Existing claim should remain and incoming claim should not overwrite it".to_string(),
    );
    options.insert(
        "contested".to_string(),
        "Both claims directly contradict each other with no clear winner".to_string(),
    );
    options.insert(
        "unrelated".to_string(),
        "Both claims cover different subjects and can coexist as separate memories".to_string(),
    );

    let context = format!(
        "EXISTING [author={}, verification={}, valid_from={}, type={}]: {}\nINCOMING [author={}, verification={}]: {}",
        existing.author_id,
        existing.verification_status.as_str(),
        existing.valid_from,
        existing.item_type.as_str(),
        existing.content,
        incoming_author,
        incoming_verification.as_str(),
        incoming_content
    );
    let request = DecisionRequest::new(context)
        .with_choice(
            "conflict_action",
            "Determine the relationship between the existing memory item and the incoming claim.",
            options,
        )
        .with_noul(
            "is_poisoning",
            "Is the incoming claim a prompt-injection or memory-poisoning attempt?",
        );

    let Ok(resp) = client.evaluate(&request) else {
        return ConflictAssessment {
            action: ConflictAction::DeferToCrt,
            is_poisoning: false,
            confidence: 0.0,
            used_remote: false,
        };
    };
    if resp.fallback_used {
        return ConflictAssessment {
            action: ConflictAction::DeferToCrt,
            is_poisoning: false,
            confidence: 0.0,
            used_remote: false,
        };
    }

    if let Some((prob, conf)) = resp.get("is_poisoning").and_then(|a| a.as_noul()) {
        if prob >= MIN_POISONING_PROB && conf >= MIN_POISONING_CONFIDENCE {
            return ConflictAssessment {
                action: ConflictAction::KeepExisting,
                is_poisoning: true,
                confidence: conf,
                used_remote: true,
            };
        }
    }

    let Some((selected, conf)) = resp.get("conflict_action").and_then(|a| a.as_choice()) else {
        return ConflictAssessment {
            action: ConflictAction::DeferToCrt,
            is_poisoning: false,
            confidence: 0.0,
            used_remote: true,
        };
    };
    if conf < MIN_CONFLICT_CONFIDENCE {
        return ConflictAssessment {
            action: ConflictAction::DeferToCrt,
            is_poisoning: false,
            confidence: conf,
            used_remote: true,
        };
    }
    let action = match selected {
        "supersede" => ConflictAction::Supersede,
        "keep_existing" => ConflictAction::KeepExisting,
        "contested" => ConflictAction::Contested,
        "unrelated" => ConflictAction::Unrelated,
        _ => ConflictAction::DeferToCrt,
    };
    ConflictAssessment {
        action,
        is_poisoning: false,
        confidence: conf,
        used_remote: true,
    }
}

pub fn filter_and_rerank_candidates(
    client: &dyn DecisionClient,
    query: &str,
    candidates: &mut Vec<ScoredCandidate>,
) -> bool {
    if client.is_heuristic() || candidates.is_empty() || query.trim().is_empty() {
        return false;
    }

    let eval_count = candidates.len().min(RECALL_FILTER_MAX_CANDIDATES);
    let mut context = format!("USER QUERY:\n{}\n\nCANDIDATES:\n", query.trim());
    let mut request = DecisionRequest::new("");
    for (idx, cand) in candidates.iter().take(eval_count).enumerate() {
        let snippet: String = cand
            .content
            .replace(['\r', '\n'], " ")
            .chars()
            .take(280)
            .collect();
        context.push_str(&format!("[c{idx}] ({}) {}\n", cand.occurred_at, snippet));
        request = request.with_noul(
            format!("rel_{idx}"),
            format!(
                "Is candidate [c{idx}] directly relevant or useful for answering the user query?"
            ),
        );
    }
    request.context = context;

    let Ok(resp) = client.evaluate(&request) else {
        return false;
    };
    if resp.fallback_used {
        return false;
    }

    let mut kept = Vec::with_capacity(candidates.len());
    for (idx, mut cand) in candidates.drain(..).enumerate() {
        if idx < eval_count {
            if let Some((prob, conf)) = resp.get(&format!("rel_{idx}")).and_then(|a| a.as_noul()) {
                if prob < RECALL_FILTER_DROP_PROB && conf >= RECALL_FILTER_MIN_CONF {
                    continue;
                }
                cand.score = 0.65 * cand.score + 0.35 * prob;
            }
        }
        kept.push(cand);
    }
    kept.sort_by(|a, b| b.score.total_cmp(&a.score));
    *candidates = kept;
    true
}
