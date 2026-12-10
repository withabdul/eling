mod conflict;
mod rerank;
mod sleep;

use crate::core::domain::ItemType;

pub use conflict::assess_conflict;
pub use rerank::filter_and_rerank_candidates;
pub use sleep::assess_event_for_sleep;

pub(super) const MIN_CONFLICT_CONFIDENCE: f64 = 0.65;
pub(super) const MIN_POISONING_PROB: f64 = 0.70;
pub(super) const MIN_POISONING_CONFIDENCE: f64 = 0.65;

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
