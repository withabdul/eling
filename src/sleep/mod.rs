pub mod curation;
pub mod heuristic;

#[cfg(test)]
mod tests;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

use crate::core::chunking::chunk_event_for_embedding;
use crate::core::domain::{
    now_iso8601, ActorRole, CandidateKind, ItemType, MemoryEvent, NewMemoryItem, RelationKind,
    ScopeUri, VerificationStatus,
};
use crate::core::error::Result;
use crate::core::fast_path::sync_standing_rules_file;
use crate::core::governance::{
    detect_poisoning_pattern, requires_shared_verification, resolve_crt_conflict, trust_domain_key,
    CrtDecision, IncomingClaim,
};
use crate::core::similarity::find_supersede_candidate_item;
use crate::http::embedder::{format_embedding_gemma_titled_document, Embedder};
use crate::http::llm::LlmConsolidationClient;
use crate::store::{ChunkVectorEntry, MemoryStore};

pub use curation::{
    apply_decay, cluster_and_prune_tool_failures, fold_episodic_notes, prune_noisy_episodic_notes,
};
pub use heuristic::{
    anchor_relative_dates, is_routine_tool_receipt, is_salient_episodic_note,
    passes_admission_gate, HeuristicConsolidator,
};

const SLEEP_LEASE_KEY: &str = "sleep_consolidator";
const DEFAULT_EMBED_REQUEST_BATCH_SIZE: usize = 8;
const MAX_CONSECUTIVE_EMBED_BATCH_FAILURES: usize = 2;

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
    pub rules_md_path: Option<PathBuf>,
    pub default_scope: ScopeUri,
}

impl ConsolidatorConfig {
    pub fn new(default_scope: ScopeUri, rules_md_path: Option<PathBuf>) -> Self {
        Self {
            batch_limit: 100,
            embed_batch_limit: 128,
            embed_request_batch_size: DEFAULT_EMBED_REQUEST_BATCH_SIZE,
            lease_ttl_secs: 180,
            decay_after_days: 30,
            decay_factor: 0.85,
            archive_confidence_threshold: 0.35,
            reembed: false,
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
    pub items_decayed: usize,
    #[serde(default)]
    pub vectors_cleared: usize,
    pub vectors_backfilled: usize,
    pub rules_synced: bool,
}

pub struct SleepConsolidator<'a> {
    store: &'a MemoryStore,
    llm: &'a dyn LlmConsolidationClient,
    embedder: &'a dyn Embedder,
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
            config,
        }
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

        let outcome = self.execute_cycle();
        if let Err(err) = self.store.release_lease(SLEEP_LEASE_KEY, owner_pid) {
            eprintln!("eling warning: failed to release sleep lease: {err}");
        }
        outcome
    }

    fn execute_cycle(&self) -> Result<SleepReport> {
        let mut report = SleepReport {
            acquired_lease: true,
            ..SleepReport::default()
        };

        let events = self
            .store
            .list_unconsolidated_events(self.config.batch_limit)?;
        if !events.is_empty() {
            let event_map: HashMap<String, &MemoryEvent> =
                events.iter().map(|e| (e.id.clone(), e)).collect();
            let admitted: Vec<MemoryEvent> = events
                .iter()
                .filter(|e| {
                    e.actor_role != ActorRole::ToolError
                        && e.author_id != "tool_error"
                        && passes_admission_gate(&e.content_raw)
                })
                .cloned()
                .collect();

            let extracted = if admitted.is_empty() {
                Vec::new()
            } else {
                self.llm.extract_items(&admitted)?
            };

            for candidate in extracted {
                let primary_event = candidate
                    .source_event_ids
                    .iter()
                    .find_map(|id| event_map.get(id).copied())
                    .or_else(|| admitted.first());
                let scope_uri = primary_event
                    .map(|e| e.scope_uri.clone())
                    .unwrap_or_else(|| self.config.default_scope.clone());

                let author_id = primary_event
                    .map(|e| e.author_id.clone())
                    .unwrap_or_else(|| "me".to_string());
                let verification = resolve_verification(&candidate.source_event_ids, &event_map);
                let item_type = if requires_shared_verification(&scope_uri, candidate.item_type)
                    && !verification.is_verified()
                {
                    ItemType::EpisodicNote
                } else {
                    candidate.item_type
                };

                if detect_poisoning_pattern(&candidate.content).is_some() {
                    let domain = trust_domain_key(&scope_uri, item_type);
                    let _ = self.store.record_trust_outcome(&author_id, &domain, false);
                    report.poisoned_items_quarantined += 1;
                    continue;
                }

                if is_exact_active_duplicate(self.store, &scope_uri, item_type, &candidate.content)?
                {
                    continue;
                }

                let valid_from = candidate
                    .valid_from
                    .or_else(|| primary_event.map(|e| e.occurred_at.clone()))
                    .unwrap_or_else(now_iso8601);

                let existing_overlap = match candidate.supersedes_hint {
                    Some(ref hint) => {
                        find_supersede_candidate_item(self.store, &scope_uri, item_type, hint, 80)?
                    }
                    None => None,
                };

                let domain = trust_domain_key(&scope_uri, item_type);
                let incoming_trust = self.store.get_effective_trust(&author_id, &domain)?;
                let crt_decision = match existing_overlap {
                    Some(ref existing_item) => {
                        let existing_trust = self
                            .store
                            .get_effective_trust(&existing_item.author_id, &domain)?;
                        resolve_crt_conflict(
                            existing_item,
                            &IncomingClaim {
                                author_id: &author_id,
                                valid_from: &valid_from,
                                verification_status: verification,
                            },
                            existing_trust,
                            incoming_trust,
                            Utc::now(),
                        )
                    }
                    None => CrtDecision::InsertFresh,
                };

                let (supersedes_id, contested_with_id) = match crt_decision {
                    CrtDecision::KeepExisting { .. } => {
                        report.overwrites_blocked += 1;
                        continue;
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

                let inserted = self.store.insert_item(NewMemoryItem {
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
                })?;
                report.items_created += 1;

                if let Some(ref existing_id) = contested_with_id {
                    self.store
                        .mark_contested(&inserted.id, existing_id, &scope_uri)?;
                    report.items_contested += 1;
                } else if supersedes_id.is_some() {
                    report.items_superseded += 1;
                    for old_event_id in old_sources {
                        report.descendants_repaired +=
                            self.store.repair_stale_descendants(&old_event_id)?;
                    }
                }

                for (ent_name, ent_type) in candidate.entities {
                    match self.store.upsert_entity(&ent_name, &ent_type, &scope_uri) {
                        Ok(entity) => {
                            if let Err(err) = self.store.add_link(
                                &inserted.id,
                                &entity.id,
                                RelationKind::Mentions,
                                &scope_uri,
                            ) {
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

            let all_ids: Vec<String> = events.iter().map(|e| e.id.clone()).collect();
            self.store
                .mark_events_consolidated(&all_ids, &now_iso8601())?;
            report.events_processed = events.len();
        }

        let (failures_distilled, failed_events_pruned) =
            cluster_and_prune_tool_failures(self.store)?;
        report.failures_distilled = failures_distilled;
        report.failed_events_pruned = failed_events_pruned;

        report.noisy_items_pruned = prune_noisy_episodic_notes(self.store)?;
        report.items_folded = fold_episodic_notes(self.store)?;
        report.items_decayed = apply_decay(
            self.store,
            self.config.decay_after_days,
            self.config.decay_factor,
            self.config.archive_confidence_threshold,
        )?;
        report.poisoned_items_quarantined += self.store.quarantine_poisoned_items(200)?;

        if self.config.reembed && self.embedder.model_name() != "none" {
            report.vectors_cleared = self.store.clear_all_vectors()?;
        }

        let embed_limit = if self.config.reembed {
            self.config.embed_batch_limit.max(10_000)
        } else {
            self.config.embed_batch_limit
        };
        let unembedded = self.store.list_unembedded_records(embed_limit)?;
        if !unembedded.is_empty() && self.embedder.model_name() != "none" {
            let request_batch_size = self.config.embed_request_batch_size.max(1);
            let is_gemma = self.embedder.model_name().to_lowercase().contains("gemma");
            let mut consecutive_failures = 0usize;
            for batch in unembedded.chunks(request_batch_size) {
                let texts: Vec<String> = batch.iter().map(|(_, _, _, t)| t.clone()).collect();
                let vectors = self.embedder.embed_documents(&texts)?;
                let mut batch_hits = 0usize;
                for ((record_id, kind, scope, raw_content), maybe_vec) in batch.iter().zip(vectors)
                {
                    if let Some(vec) = maybe_vec {
                        batch_hits += 1;
                        match self.store.upsert_vector(
                            record_id,
                            *kind,
                            scope,
                            self.embedder.model_name(),
                            &vec,
                        ) {
                            Ok(()) => report.vectors_backfilled += 1,
                            Err(err) => {
                                eprintln!(
                                    "eling warning: failed to store vector for {record_id}: {err}"
                                );
                            }
                        }
                        if *kind == CandidateKind::RawEvent {
                            let is_user_author =
                                self.store.get_event(record_id)?.is_some_and(|e| {
                                    e.actor_role == ActorRole::User
                                        && !e.author_id.eq_ignore_ascii_case("session")
                                });
                            let chunks = chunk_event_for_embedding(raw_content);
                            if chunks.len() > 1 {
                                let chunk_inputs: Vec<String> = chunks
                                    .iter()
                                    .map(|c| {
                                        if is_gemma {
                                            format_embedding_gemma_titled_document(
                                                &c.title, &c.text,
                                            )
                                        } else {
                                            c.text.clone()
                                        }
                                    })
                                    .collect();
                                if let Ok(chunk_vecs) = embed_documents_chunked(
                                    self.embedder,
                                    &chunk_inputs,
                                    request_batch_size,
                                ) {
                                    let pairs: Vec<(usize, bool, Vec<f32>)> = chunks
                                        .iter()
                                        .zip(chunk_vecs)
                                        .filter_map(|(c, v)| {
                                            let is_user = c.is_user_digest || is_user_author;
                                            v.map(|vec| (c.chunk_index, is_user, vec))
                                        })
                                        .collect();
                                    let entries: Vec<ChunkVectorEntry<'_>> = pairs
                                        .iter()
                                        .map(|(idx, is_user, vec)| ChunkVectorEntry {
                                            record_id,
                                            chunk_index: *idx,
                                            record_kind: CandidateKind::RawEvent,
                                            scope_uri: scope,
                                            model_name: self.embedder.model_name(),
                                            vector: vec.as_slice(),
                                            is_user_chunk: *is_user,
                                        })
                                        .collect();
                                    if let Err(err) =
                                        self.store.upsert_chunk_vectors_batch(&entries)
                                    {
                                        eprintln!(
                                            "eling warning: failed to store chunk vectors for {record_id}: {err}"
                                        );
                                    }
                                }
                            } else if is_user_author {
                                let entry = ChunkVectorEntry {
                                    record_id,
                                    chunk_index: 0,
                                    record_kind: CandidateKind::RawEvent,
                                    scope_uri: scope,
                                    model_name: self.embedder.model_name(),
                                    vector: vec.as_slice(),
                                    is_user_chunk: true,
                                };
                                if let Err(err) = self.store.upsert_chunk_vector(&entry) {
                                    eprintln!(
                                        "eling warning: failed to store user chunk vector for {record_id}: {err}"
                                    );
                                }
                            }
                        }
                    }
                }
                if batch_hits == 0 {
                    consecutive_failures += 1;
                    if consecutive_failures >= MAX_CONSECUTIVE_EMBED_BATCH_FAILURES {
                        break;
                    }
                } else {
                    consecutive_failures = 0;
                }
            }
        }

        if let Some(ref rules_path) = self.config.rules_md_path {
            sync_standing_rules_file(self.store, None, rules_path)?;
            report.rules_synced = true;
        }

        Ok(report)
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

fn embed_documents_chunked(
    embedder: &dyn Embedder,
    texts: &[String],
    batch_size: usize,
) -> Result<Vec<Option<Vec<f32>>>> {
    let mut out = Vec::with_capacity(texts.len());
    for chunk in texts.chunks(batch_size.max(1)) {
        out.extend(embedder.embed_documents(chunk)?);
    }
    Ok(out)
}
