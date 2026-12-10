use crate::core::domain::{MemoryItem, VerificationStatus};
use crate::core::error::Result;
use crate::core::governance::{resolve_crt_conflict, CrtDecision, IncomingClaim};
use crate::http::decision::{assess_conflict, ConflictAction, DecisionClient};
use crate::store::MemoryStore;
use chrono::Utc;

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_candidate_conflict(
    store: &MemoryStore,
    decision: &dyn DecisionClient,
    existing_overlap: Option<&MemoryItem>,
    content: &str,
    author_id: &str,
    valid_from: &str,
    verification: VerificationStatus,
    domain: &str,
    incoming_trust: f64,
) -> Result<(CrtDecision, bool)> {
    let Some(existing_item) = existing_overlap else {
        return Ok((CrtDecision::InsertFresh, false));
    };
    let existing_trust = store.get_effective_trust(&existing_item.author_id, domain)?;
    let base_crt = resolve_crt_conflict(
        existing_item,
        &IncomingClaim {
            author_id,
            valid_from,
            verification_status: verification,
        },
        existing_trust,
        incoming_trust,
        Utc::now(),
    );
    if decision.is_heuristic() {
        return Ok((base_crt, false));
    }
    let assessed = assess_conflict(decision, existing_item, content, author_id, verification);
    if assessed.is_poisoning {
        Ok((base_crt, true))
    } else {
        Ok((
            merge_conflict_decision(
                base_crt,
                assessed.action,
                existing_item,
                author_id,
                verification,
            ),
            false,
        ))
    }
}

fn merge_conflict_decision(
    base_crt: CrtDecision,
    action: ConflictAction,
    existing: &MemoryItem,
    incoming_author: &str,
    incoming_verification: VerificationStatus,
) -> CrtDecision {
    match action {
        ConflictAction::DeferToCrt => base_crt,
        ConflictAction::Unrelated => CrtDecision::InsertFresh,
        ConflictAction::KeepExisting => match base_crt {
            CrtDecision::SupersedeExisting {
                existing_id,
                new_score,
                existing_score,
            }
            | CrtDecision::MarkContested {
                existing_id,
                new_score,
                existing_score,
            }
            | CrtDecision::KeepExisting {
                existing_id,
                new_score,
                existing_score,
            } => {
                let same_author_confirmed =
                    existing.author_id.eq_ignore_ascii_case(incoming_author)
                        && incoming_verification == VerificationStatus::UserConfirmed;
                if same_author_confirmed {
                    CrtDecision::SupersedeExisting {
                        existing_id,
                        new_score,
                        existing_score,
                    }
                } else {
                    CrtDecision::KeepExisting {
                        existing_id,
                        new_score,
                        existing_score,
                    }
                }
            }
            CrtDecision::InsertFresh => CrtDecision::InsertFresh,
        },
        ConflictAction::Supersede => match base_crt {
            CrtDecision::MarkContested {
                existing_id,
                new_score,
                existing_score,
            } => CrtDecision::SupersedeExisting {
                existing_id,
                new_score,
                existing_score,
            },
            other => other,
        },
        ConflictAction::Contested => match base_crt {
            CrtDecision::SupersedeExisting {
                existing_id,
                new_score,
                existing_score,
            } if !existing.author_id.eq_ignore_ascii_case(incoming_author)
                && !incoming_verification.is_verified() =>
            {
                CrtDecision::MarkContested {
                    existing_id,
                    new_score,
                    existing_score,
                }
            }
            other => other,
        },
    }
}
