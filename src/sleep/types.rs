use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::core::domain::ScopeUri;
use crate::http::decision::parse_env_bool;

pub(super) const DEFAULT_EMBED_REQUEST_BATCH_SIZE: usize = 8;

#[derive(Debug, Clone)]
pub struct ConsolidatorConfig {
    pub batch_limit: usize,
    pub embed_batch_limit: usize,
    pub embed_request_batch_size: usize,
    pub lease_ttl_secs: i64,
    pub decay_after_days: i64,
    pub decay_factor: f64,
    pub archive_confidence_threshold: f64,
    pub reembed: bool,
    pub semantic_dedup: bool,
    pub semantic_dedup_threshold: f64,
    pub llm_fold: bool,
    pub rules_md_path: Option<PathBuf>,
    pub default_scope: ScopeUri,
}

impl ConsolidatorConfig {
    pub fn new(default_scope: ScopeUri, rules_md_path: Option<PathBuf>) -> Self {
        let semantic_dedup = parse_env_bool("ELING_SLEEP_SEMANTIC_DEDUP");
        let semantic_dedup_threshold = std::env::var("ELING_SLEEP_SEMANTIC_DEDUP_THRESHOLD")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.88);
        let llm_fold = parse_env_bool("ELING_SLEEP_LLM_FOLD");
        Self {
            batch_limit: 100,
            embed_batch_limit: 128,
            embed_request_batch_size: DEFAULT_EMBED_REQUEST_BATCH_SIZE,
            lease_ttl_secs: 180,
            decay_after_days: 30,
            decay_factor: 0.85,
            archive_confidence_threshold: 0.35,
            reembed: false,
            semantic_dedup,
            semantic_dedup_threshold,
            llm_fold,
            rules_md_path,
            default_scope,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SleepReport {
    pub acquired_lease: bool,
    pub events_processed: usize,
    pub items_created: usize,
    pub items_superseded: usize,
    #[serde(default)]
    pub items_contested: usize,
    #[serde(default)]
    pub overwrites_blocked: usize,
    #[serde(default)]
    pub poisoned_items_quarantined: usize,
    pub descendants_repaired: usize,
    pub failures_distilled: usize,
    pub failed_events_pruned: usize,
    #[serde(default)]
    pub noisy_items_pruned: usize,
    pub items_folded: usize,
    #[serde(default)]
    pub items_deduped: usize,
    pub items_decayed: usize,
    #[serde(default)]
    pub vectors_cleared: usize,
    pub vectors_backfilled: usize,
    pub rules_synced: bool,
}
