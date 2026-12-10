pub mod adapters;
mod config;
mod heuristic;
pub mod tasks;
mod types;

#[cfg(test)]
mod tests;

pub use adapters::{GeminiDecisionClient, HttpDecisionClient, JevDecisionClient};
pub use config::{parse_env_bool, DecisionConfig};
pub(crate) use heuristic::evaluate_heuristic_fallback;
pub use heuristic::HeuristicDecisionClient;
pub use tasks::{
    assess_conflict, assess_event_for_sleep, filter_and_rerank_candidates, ConflictAction,
    ConflictAssessment, SleepEventAssessment,
};
pub use types::{
    DecisionAnswer, DecisionClient, DecisionQuestion, DecisionRequest, DecisionResponse,
};
