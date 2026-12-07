use std::sync::Mutex;

use crate::core::domain::{NewEvent, ScopeUri, VerificationStatus};
use crate::core::error::Result;
use crate::http::embedder::Embedder;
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
