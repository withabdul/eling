use std::sync::Mutex;

use crate::core::domain::{
    ActorRole, CandidateKind, ItemType, NewEvent, NewMemoryItem, ScopeUri, VerificationStatus,
};
use crate::core::error::Result;
use crate::http::embedder::Embedder;
use crate::http::llm::LlmConsolidationClient;
use crate::store::MemoryStore;

use super::{
    anchor_relative_dates, is_salient_episodic_note, passes_admission_gate,
    prune_noisy_episodic_notes, ConsolidatorConfig, HeuristicConsolidator, SleepConsolidator,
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
    assert!(!passes_admission_gate("1. cocok 2. oke sip"));
    assert!(!passes_admission_gate("nice, dah ijo bro"));
    assert!(!passes_admission_gate("all good bro, thanks for ur help"));
    assert!(!passes_admission_gate("gausah ntar ae, tengkyu ya btw"));
    assert!(!passes_admission_gate("commit dan push dulu"));
    assert!(!passes_admission_gate("coba cek memory timeline"));
    assert!(!passes_admission_gate("emang 0.3 blm di release?"));
    assert!(!passes_admission_gate(
        "bro, kita udah ada kurasi belom sih? atau belum ya?"
    ));
    assert!(!passes_admission_gate(
        "Verified command succeeded: cargo test --all-targets"
    ));

    assert!(passes_admission_gate("We migrated storage to SQLite WAL"));
    assert!(passes_admission_gate(
        "DB nya terpusat 1 lokal, mode server ntar aja, taro ke plan"
    ));
    assert!(passes_admission_gate(
        "bro, hari ini gw bakal interview di PT Dirgantara sebagai CRM. butuh slide ga ya?"
    ));
    assert!(is_salient_episodic_note(
        "DB nya terpusat 1 lokal, mode server ntar aja, taro ke plan",
        false
    ));
    assert!(!is_salient_episodic_note(
        "I mean, untuk exe file nya",
        false
    ));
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
fn heuristic_skips_routine_tool_receipts_and_keeps_explicit_skills() -> Result<()> {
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
    assert_eq!(extracted.len(), 1);
    assert_eq!(extracted[0].item_type, ItemType::ProceduralSkill);
    Ok(())
}

#[test]
fn prune_noisy_episodic_notes_removes_chitchat_and_tool_receipts_only() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");
    let noise_chat = store.insert_item(NewMemoryItem {
        item_type: ItemType::EpisodicNote,
        scope_uri: scope.clone(),
        author_id: "me".to_string(),
        content: "[Folded 2 notes on 2026-12-07] commit dan push dulu ; commit push bre"
            .to_string(),
        source_event_ids: vec![],
        valid_from: Some("2026-12-07T07:46:32Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.75,
        verification_status: VerificationStatus::Unverified,
    })?;
    let noise_tool = store.insert_item(NewMemoryItem {
        item_type: ItemType::EpisodicNote,
        scope_uri: scope.clone(),
        author_id: "tool".to_string(),
        content: "[Folded 10 notes on 2026-12-07] Verified command succeeded: rtk rg -n tests"
            .to_string(),
        source_event_ids: vec![],
        valid_from: Some("2026-12-07T08:04:59Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.95,
        verification_status: VerificationStatus::ToolVerified,
    })?;
    let kept_plan = store.insert_item(NewMemoryItem {
        item_type: ItemType::EpisodicNote,
        scope_uri: scope.clone(),
        author_id: "me".to_string(),
        content: "DB nya terpusat 1 lokal, mode server ntar aja, taro ke plan".to_string(),
        source_event_ids: vec![],
        valid_from: Some("2026-12-07T07:23:20Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.75,
        verification_status: VerificationStatus::Unverified,
    })?;

    let pruned = prune_noisy_episodic_notes(&store)?;
    assert_eq!(pruned, 2);
    assert!(store.get_item(&noise_chat.id)?.is_none());
    assert!(store.get_item(&noise_tool.id)?.is_none());
    assert!(store.get_item(&kept_plan.id)?.is_some());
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

struct MixedValidityLlm;

impl LlmConsolidationClient for MixedValidityLlm {
    fn extract_items(
        &self,
        events: &[crate::core::domain::MemoryEvent],
    ) -> Result<Vec<crate::http::llm::ExtractedCandidate>> {
        let src = events.first().map(|e| e.id.clone()).unwrap_or_default();
        Ok(vec![
            crate::http::llm::ExtractedCandidate {
                item_type: ItemType::SemanticFact,
                content: "   ".to_string(),
                source_event_ids: vec![src.clone()],
                valid_from: None,
                supersedes_hint: None,
                confidence: 0.9,
                entities: vec![],
            },
            crate::http::llm::ExtractedCandidate {
                item_type: ItemType::SemanticFact,
                content: "Database uses SQLite WAL mode for local writes".to_string(),
                source_event_ids: vec![src],
                valid_from: None,
                supersedes_hint: None,
                confidence: 0.9,
                entities: vec![],
            },
        ])
    }
}

#[test]
fn sleep_isolates_invalid_candidate_without_aborting_cycle() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");
    store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "me".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Database uses SQLite WAL mode for local writes".to_string(),
        occurred_at: None,
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;

    let embedder = RecordingEmbedder::new(vec![]);
    let llm = MixedValidityLlm;
    let config = ConsolidatorConfig::new(scope, None);
    let consolidator = SleepConsolidator::new(&store, &llm, &embedder, config);

    let report = consolidator.run_once(7, |_| false)?;
    assert!(report.acquired_lease);
    assert_eq!(report.items_created, 1);
    assert_eq!(report.events_processed, 1);
    assert_eq!(store.list_unconsolidated_events(10)?.len(), 0);
    Ok(())
}
