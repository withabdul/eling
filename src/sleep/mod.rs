mod backfill;
mod conflict;
pub mod curation;
pub mod heuristic;
mod pipeline;
mod types;

#[cfg(test)]
mod tests;

use crate::core::error::Result;
use crate::core::fast_path::sync_standing_rules_file;
use crate::http::decision::{DecisionClient, HeuristicDecisionClient};
use crate::http::embedder::Embedder;
use crate::http::llm::LlmConsolidationClient;
use crate::store::MemoryStore;

pub use curation::{
    apply_decay, cluster_and_prune_tool_failures, fold_episodic_notes,
    fold_episodic_notes_with_options, prune_noisy_episodic_notes, semantic_dedup_items,
};
pub use heuristic::{
    anchor_relative_dates, is_routine_tool_receipt, is_salient_episodic_note,
    passes_admission_gate, HeuristicConsolidator,
};
pub use types::{ConsolidatorConfig, SleepReport};

pub(super) const SLEEP_LEASE_KEY: &str = "sleep_consolidator";
static DEFAULT_DECISION_CLIENT: HeuristicDecisionClient = HeuristicDecisionClient;

pub struct SleepConsolidator<'a> {
    store: &'a MemoryStore,
    llm: &'a dyn LlmConsolidationClient,
    embedder: &'a dyn Embedder,
    decision: &'a dyn DecisionClient,
    config: ConsolidatorConfig,
}

impl<'a> SleepConsolidator<'a> {
    pub fn new(
        store: &'a MemoryStore,
        llm: &'a dyn LlmConsolidationClient,
        embedder: &'a dyn Embedder,
        config: ConsolidatorConfig,
    ) -> Self {
        Self {
            store,
            llm,
            embedder,
            decision: &DEFAULT_DECISION_CLIENT,
            config,
        }
    }

    pub fn with_decision_client(mut self, decision: &'a dyn DecisionClient) -> Self {
        self.decision = decision;
        self
    }

    pub fn run_once<F>(&self, owner_pid: u32, is_pid_alive: F) -> Result<SleepReport>
    where
        F: Fn(u32) -> bool,
    {
        let acquired = self.store.try_acquire_lease(
            SLEEP_LEASE_KEY,
            owner_pid,
            self.config.lease_ttl_secs,
            is_pid_alive,
        )?;
        if !acquired {
            return Ok(SleepReport {
                acquired_lease: false,
                ..SleepReport::default()
            });
        }

        let outcome = self.execute_cycle(owner_pid);
        if let Err(err) = self.store.release_lease(SLEEP_LEASE_KEY, owner_pid) {
            eprintln!("eling warning: failed to release sleep lease: {err}");
        }
        outcome
    }

    fn execute_cycle(&self, owner_pid: u32) -> Result<SleepReport> {
        let mut report = SleepReport {
            acquired_lease: true,
            ..SleepReport::default()
        };

        pipeline::consolidate_unconsolidated_events(
            self.store,
            self.llm,
            self.decision,
            &self.config,
            &mut report,
        )?;

        let (failures_distilled, failed_events_pruned) =
            cluster_and_prune_tool_failures(self.store)?;
        report.failures_distilled = failures_distilled;
        report.failed_events_pruned = failed_events_pruned;

        report.noisy_items_pruned = prune_noisy_episodic_notes(self.store)?;
        report.items_folded = fold_episodic_notes_with_options(
            self.store,
            self.config.llm_fold.then_some(self.llm),
            self.config.semantic_dedup,
            0.82,
        )?;
        report.items_decayed = apply_decay(
            self.store,
            self.config.decay_after_days,
            self.config.decay_factor,
            self.config.archive_confidence_threshold,
        )?;
        report.poisoned_items_quarantined += self.store.quarantine_poisoned_items(200)?;

        backfill::backfill_vectors(
            self.store,
            self.embedder,
            &self.config,
            owner_pid,
            &mut report,
        )?;

        if self.config.semantic_dedup {
            report.items_deduped =
                semantic_dedup_items(self.store, self.config.semantic_dedup_threshold)?;
        }

        if let Some(ref rules_path) = self.config.rules_md_path {
            sync_standing_rules_file(self.store, None, rules_path)?;
            report.rules_synced = true;
        }

        Ok(report)
    }
}
