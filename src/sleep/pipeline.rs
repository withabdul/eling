use std::collections::{HashMap, HashSet};

use crate::core::domain::{
    now_iso8601, ActorRole, ItemType, MemoryEvent, NewMemoryItem, RelationKind, ScopeUri,
    VerificationStatus,
};
use crate::core::error::{ElingError, Result};
use crate::core::governance::{
    detect_poisoning_pattern, requires_shared_verification, trust_domain_key, CrtDecision,
};
use crate::core::similarity::find_supersede_candidate_item;
use crate::http::decision::{assess_event_for_sleep, DecisionClient, SleepEventAssessment};
use crate::http::llm::{ExtractedCandidate, LlmConsolidationClient};
use crate::store::MemoryStore;

use super::conflict::resolve_candidate_conflict;

use super::heuristic::{
    build_candidate_from_assessment, is_routine_tool_receipt, passes_admission_gate,
};
use super::{ConsolidatorConfig, SleepReport};

pub(super) fn consolidate_unconsolidated_events(
    store: &MemoryStore,
    llm: &dyn LlmConsolidationClient,
    decision: &dyn DecisionClient,
    config: &ConsolidatorConfig,
    report: &mut SleepReport,
) -> Result<()> {
    let events = store.list_unconsolidated_events(config.batch_limit)?;
    if events.is_empty() {
        return Ok(());
    }

    let event_map: HashMap<String, &MemoryEvent> =
        events.iter().map(|e| (e.id.clone(), e)).collect();
    let (admitted, decision_assessments) = admit_events(store, decision, &events, report);

    let extracted = extract_candidates(llm, &admitted, &decision_assessments)?;

    for candidate in extracted {
        process_candidate(
            store,
            decision,
            config,
            candidate,
            &admitted,
            &event_map,
            &decision_assessments,
            report,
        )?;
    }

    let all_ids: Vec<String> = events.iter().map(|e| e.id.clone()).collect();
    store.mark_events_consolidated(&all_ids, &now_iso8601())?;
    report.events_processed = events.len();
    Ok(())
}

fn admit_events(
    store: &MemoryStore,
    decision: &dyn DecisionClient,
    events: &[MemoryEvent],
    report: &mut SleepReport,
) -> (Vec<MemoryEvent>, HashMap<String, SleepEventAssessment>) {
    let mut admitted = Vec::new();
    let mut assessments = HashMap::new();
    for event in events {
        if event.actor_role == ActorRole::ToolError
            || event.author_id == "tool_error"
            || is_routine_tool_receipt(&event.content_raw)
        {
            continue;
        }
        if decision.is_heuristic() {
            if passes_admission_gate(&event.content_raw) {
                admitted.push(event.clone());
            }
            continue;
        }
        let assessment = assess_event_for_sleep(decision, event);
        if assessment.is_poisoning {
            let domain = trust_domain_key(&event.scope_uri, ItemType::EpisodicNote);
            let _ = store.record_trust_outcome(&event.author_id, &domain, false);
            report.poisoned_items_quarantined += 1;
            continue;
        }
        if assessment.admit {
            assessments.insert(event.id.clone(), assessment);
            admitted.push(event.clone());
        }
    }
    (admitted, assessments)
}

fn extract_candidates(
    llm: &dyn LlmConsolidationClient,
    admitted: &[MemoryEvent],
    decision_assessments: &HashMap<String, SleepEventAssessment>,
) -> Result<Vec<ExtractedCandidate>> {
    let mut extracted = if admitted.is_empty() {
        Vec::new()
    } else {
        llm.extract_items(admitted)?
    };
    if decision_assessments.is_empty() {
        return Ok(extracted);
    }
    let covered_ids: HashSet<String> = extracted
        .iter()
        .flat_map(|c| c.source_event_ids.iter().cloned())
        .collect();
    for event in admitted {
        if covered_ids.contains(&event.id) {
            continue;
        }
        if let Some(assessment) = decision_assessments.get(&event.id) {
            if assessment.used_remote {
                if let Some(item_type) = assessment.item_type {
                    extracted.push(build_candidate_from_assessment(
                        event,
                        item_type,
                        assessment.confidence,
                    ));
                }
            }
        }
    }
    Ok(extracted)
}

#[allow(clippy::too_many_arguments)]
fn process_candidate(
    store: &MemoryStore,
    decision: &dyn DecisionClient,
    config: &ConsolidatorConfig,
    mut candidate: ExtractedCandidate,
    admitted: &[MemoryEvent],
    event_map: &HashMap<String, &MemoryEvent>,
    decision_assessments: &HashMap<String, SleepEventAssessment>,
    report: &mut SleepReport,
) -> Result<()> {
    let primary_event = candidate
        .source_event_ids
        .iter()
        .find_map(|id| event_map.get(id).copied())
        .or_else(|| admitted.first());
    let scope_uri = primary_event
        .map(|e| e.scope_uri.clone())
        .unwrap_or_else(|| config.default_scope.clone());
    let author_id = primary_event
        .map(|e| e.author_id.clone())
        .unwrap_or_else(|| "me".to_string());
    let verification = resolve_verification(&candidate.source_event_ids, event_map);

    if let Some(assessment) = primary_event.and_then(|e| decision_assessments.get(&e.id)) {
        if assessment.used_remote {
            if let Some(decided_type) = assessment.item_type {
                candidate.item_type = decided_type;
                if matches!(
                    decided_type,
                    ItemType::StandingRule | ItemType::Preference | ItemType::SemanticFact
                ) && candidate.supersedes_hint.is_none()
                {
                    candidate.supersedes_hint = Some(candidate.content.clone());
                }
            }
            candidate.confidence =
                ((candidate.confidence + assessment.confidence) * 0.5).clamp(0.0, 1.0);
        }
    }

    let item_type = if requires_shared_verification(&scope_uri, candidate.item_type)
        && !verification.is_verified()
    {
        ItemType::EpisodicNote
    } else {
        candidate.item_type
    };

    if detect_poisoning_pattern(&candidate.content).is_some() {
        let domain = trust_domain_key(&scope_uri, item_type);
        let _ = store.record_trust_outcome(&author_id, &domain, false);
        report.poisoned_items_quarantined += 1;
        return Ok(());
    }

    if is_exact_active_duplicate(store, &scope_uri, item_type, &candidate.content)? {
        return Ok(());
    }

    let valid_from = candidate
        .valid_from
        .or_else(|| primary_event.map(|e| e.occurred_at.clone()))
        .unwrap_or_else(now_iso8601);

    let existing_overlap = match candidate.supersedes_hint {
        Some(ref hint) => find_supersede_candidate_item(store, &scope_uri, item_type, hint, 80)?,
        None => None,
    };

    let domain = trust_domain_key(&scope_uri, item_type);
    let incoming_trust = store.get_effective_trust(&author_id, &domain)?;
    let (crt_decision, poisoned_conflict) = resolve_candidate_conflict(
        store,
        decision,
        existing_overlap.as_ref(),
        &candidate.content,
        &author_id,
        &valid_from,
        verification,
        &domain,
        incoming_trust,
    )?;

    if poisoned_conflict {
        let _ = store.record_trust_outcome(&author_id, &domain, false);
        report.poisoned_items_quarantined += 1;
        return Ok(());
    }

    let (supersedes_id, contested_with_id) = match crt_decision {
        CrtDecision::KeepExisting { .. } => {
            report.overwrites_blocked += 1;
            return Ok(());
        }
        CrtDecision::SupersedeExisting { existing_id, .. } => (Some(existing_id), None),
        CrtDecision::MarkContested { existing_id, .. } => (None, Some(existing_id)),
        CrtDecision::InsertFresh => (None, None),
    };

    let old_sources: Vec<String> = if supersedes_id.is_some() {
        existing_overlap
            .as_ref()
            .map(|i| i.source_event_ids.clone())
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let inserted = match store.insert_item(NewMemoryItem {
        item_type,
        scope_uri: scope_uri.clone(),
        author_id,
        content: candidate.content,
        source_event_ids: candidate.source_event_ids,
        valid_from: Some(valid_from),
        valid_to: None,
        supersedes_id: supersedes_id.clone(),
        confidence: candidate.confidence.clamp(0.0, 1.0),
        verification_status: verification,
    }) {
        Ok(item) => item,
        Err(ElingError::InvalidInput(msg)) => {
            eprintln!("eling warning: skipping invalid consolidated item: {msg}");
            return Ok(());
        }
        Err(err) => return Err(err),
    };
    report.items_created += 1;

    if let Some(ref existing_id) = contested_with_id {
        store.mark_contested(&inserted.id, existing_id, &scope_uri)?;
        report.items_contested += 1;
    } else if supersedes_id.is_some() {
        report.items_superseded += 1;
        for old_event_id in old_sources {
            report.descendants_repaired += store.repair_stale_descendants(&old_event_id)?;
        }
    }

    link_entities(store, &inserted.id, &scope_uri, candidate.entities);
    Ok(())
}

fn link_entities(
    store: &MemoryStore,
    item_id: &str,
    scope_uri: &ScopeUri,
    entities: Vec<(String, String)>,
) {
    for (ent_name, ent_type) in entities {
        match store.upsert_entity(&ent_name, &ent_type, scope_uri) {
            Ok(entity) => {
                if let Err(err) =
                    store.add_link(item_id, &entity.id, RelationKind::Mentions, scope_uri)
                {
                    eprintln!(
                        "eling warning: failed to link entity '{}': {err}",
                        entity.name
                    );
                }
            }
            Err(err) => {
                eprintln!("eling warning: failed to upsert entity '{ent_name}': {err}");
            }
        }
    }
}

fn resolve_verification(
    source_ids: &[String],
    event_map: &HashMap<String, &MemoryEvent>,
) -> VerificationStatus {
    let mut best = VerificationStatus::Unverified;
    for id in source_ids {
        if let Some(evt) = event_map.get(id) {
            match evt.verification_status {
                VerificationStatus::UserConfirmed => return VerificationStatus::UserConfirmed,
                VerificationStatus::ToolVerified => best = VerificationStatus::ToolVerified,
                VerificationStatus::Unverified => {}
            }
        }
    }
    best
}

fn is_exact_active_duplicate(
    store: &MemoryStore,
    scope_uri: &ScopeUri,
    item_type: ItemType,
    content: &str,
) -> Result<bool> {
    let target = content.trim().to_lowercase();
    let existing = store.list_active_items_by_type(scope_uri, item_type, 100)?;
    Ok(existing
        .iter()
        .any(|i| i.content.trim().to_lowercase() == target))
}
