use std::sync::Mutex;

use crate::core::domain::{
    ActorRole, CandidateKind, ItemType, NewEvent, ScopeUri, VerificationStatus,
};
use crate::core::error::Result;
use crate::http::embedder::Embedder;
use crate::http::llm::LlmConsolidationClient;
use crate::store::MemoryStore;

use super::{
    anchor_relative_dates, passes_admission_gate, ConsolidatorConfig, HeuristicConsolidator,
    SleepConsolidator,
};

struct RecordingEmbedder {
    batch_sizes: Mutex<Vec<usize>>,
    fail_batches: Vec<usize>,
}

impl RecordingEmbedder {
    fn new(fail_batches: Vec<usize>) -> Self {
        Self {
            batch_sizes: Mutex::new(Vec::new()),
            fail_batches,
        }
    }

    fn recorded_sizes(&self) -> Vec<usize> {
        self.batch_sizes.lock().expect("lock poisoned").clone()
    }
}

impl Embedder for RecordingEmbedder {
    fn model_name(&self) -> &str {
        "recording-test"
    }

    fn embed_query(&self, _text: &str) -> Result<Option<Vec<f32>>> {
        Ok(Some(vec![1.0, 0.0]))
    }

    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        let mut sizes = self.batch_sizes.lock().expect("lock poisoned");
        let call_idx = sizes.len();
        sizes.push(texts.len());
        if self.fail_batches.contains(&call_idx) {
            Ok(vec![None; texts.len()])
        } else {
            Ok(vec![Some(vec![1.0, 0.0]); texts.len()])
        }
    }
}

#[test]
fn admission_gate_filters_short_or_trivial_chitchat() {
    assert!(!passes_admission_gate("ok"));
    assert!(!passes_admission_gate("terima kasih"));
    assert!(!passes_admission_gate("two words"));
    assert!(passes_admission_gate("We migrated storage to SQLite WAL"));
}

#[test]
fn anchor_relative_dates_appends_iso_references() {
    let out = anchor_relative_dates(
        "Kemarin deploy staging dan besok deploy prod",
        "2026-12-06T08:00:00Z",
    );
    assert!(out.contains("[ref:yesterday=2026-12-05]"));
    assert!(out.contains("[ref:tomorrow=2026-12-07]"));
}

#[test]
fn sleep_backfill_splits_embedding_requests_and_continues_after_single_failure() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");
    for i in 0..10 {
        store.append_event(NewEvent {
            session_id: "s1".to_string(),
            scope_uri: scope.clone(),
            author_id: "tool".to_string(),
            actor_role: ActorRole::Tool,
            content_raw: format!("ok {i}"),
            occurred_at: None,
            verification_status: VerificationStatus::Unverified,
            idempotency_key: None,
        })?;
    }

    let embedder = RecordingEmbedder::new(vec![0]);
    let llm = HeuristicConsolidator;
    let mut config = ConsolidatorConfig::new(scope, None);
    config.embed_request_batch_size = 4;

    let consolidator = SleepConsolidator::new(&store, &llm, &embedder, config);
    let report = consolidator.run_once(1, |_| false)?;

    assert_eq!(embedder.recorded_sizes(), vec![4, 4, 2]);
    assert_eq!(report.vectors_backfilled, 6);
    Ok(())
}

#[test]
fn sleep_backfill_stops_after_consecutive_embedding_failures() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");
    for i in 0..12 {
        store.append_event(NewEvent {
            session_id: "s1".to_string(),
            scope_uri: scope.clone(),
            author_id: "tool".to_string(),
            actor_role: ActorRole::Tool,
            content_raw: format!("ok {i}"),
            occurred_at: None,
            verification_status: VerificationStatus::Unverified,
            idempotency_key: None,
        })?;
    }

    let embedder = RecordingEmbedder::new(vec![0, 1, 2]);
    let llm = HeuristicConsolidator;
    let mut config = ConsolidatorConfig::new(scope, None);
    config.embed_request_batch_size = 4;

    let consolidator = SleepConsolidator::new(&store, &llm, &embedder, config);
    let report = consolidator.run_once(1, |_| false)?;

    assert_eq!(embedder.recorded_sizes(), vec![4, 4]);
    assert_eq!(report.vectors_backfilled, 0);
    Ok(())
}

#[test]
fn heuristic_keeps_routine_tool_receipts_as_episodic_notes_not_skills() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");
    let receipt = store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "tool".to_string(),
        actor_role: ActorRole::Tool,
        content_raw: "Verified command succeeded: cargo test --all-targets".to_string(),
        occurred_at: Some("2026-12-07T08:00:00Z".to_string()),
        verification_status: VerificationStatus::ToolVerified,
        idempotency_key: None,
    })?;
    let explicit_skill = store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope,
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Workaround: run cargo fmt before pushing to CI".to_string(),
        occurred_at: Some("2026-12-07T08:01:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;

    let extracted = HeuristicConsolidator.extract_items(&[receipt, explicit_skill])?;
    assert_eq!(extracted.len(), 2);
    assert_eq!(extracted[0].item_type, ItemType::EpisodicNote);
    assert_eq!(extracted[1].item_type, ItemType::ProceduralSkill);
    Ok(())
}

#[test]
fn sleep_reembed_clears_existing_vectors_and_backfills_all() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");
    let evt = store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "ok 1".to_string(),
        occurred_at: None,
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;
    store.upsert_vector(
        &evt.id,
        CandidateKind::RawEvent,
        &scope,
        "old-model",
        &[1.0, 0.0, 0.0],
    )?;

    let embedder = RecordingEmbedder::new(vec![]);
    let llm = HeuristicConsolidator;
    let mut config = ConsolidatorConfig::new(scope, None);
    config.reembed = true;

    let consolidator = SleepConsolidator::new(&store, &llm, &embedder, config);
    let report = consolidator.run_once(2, |_| false)?;

    assert_eq!(report.vectors_cleared, 1);
    assert_eq!(report.vectors_backfilled, 1);
    Ok(())
}
