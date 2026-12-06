use tempfile::tempdir;

use eling::domain::{
    CandidateKind, ItemType, NewEvent, NewMemoryItem, RecallQuery, ScopeUri, VerificationStatus,
};
use eling::embedder::{Embedder, NoopEmbedder};
use eling::error::Result;
use eling::fast_path::{execute_fast_path, FastPathOutcome};
use eling::retrieval::{render_context_blocks, HybridRetriever};
use eling::store::MemoryStore;

struct EvalEmbedder;

impl EvalEmbedder {
    fn encode(text: &str) -> Vec<f32> {
        let lower = text.to_lowercase();
        let mut v = vec![0.01_f32; 4];
        if lower.contains("secret") || lower.contains("omega") || lower.contains("token") {
            v[0] = 1.0;
        }
        if lower.contains("database") || lower.contains("postgres") || lower.contains("cockroach") {
            v[1] = 1.0;
        }
        if lower.contains("theme") || lower.contains("dark") || lower.contains("light") {
            v[2] = 1.0;
        }
        if lower.contains("deploy") || lower.contains("region") || lower.contains("singapore") {
            v[3] = 1.0;
        }
        v
    }
}

impl Embedder for EvalEmbedder {
    fn model_name(&self) -> &str {
        "eval-embeddinggemma-2"
    }

    fn embed_query(&self, text: &str) -> Result<Option<Vec<f32>>> {
        Ok(Some(Self::encode(text)))
    }

    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        Ok(texts.iter().map(|t| Some(Self::encode(t))).collect())
    }
}

#[test]
fn eval_longmemeval_temporal_update_and_chronological_order() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eval-temporal");

    let e1 = store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        content_raw: "Primary production database is SQLite".to_string(),
        occurred_at: Some("2026-01-10T10:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;
    let f1 = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        content: "Primary production database is SQLite".to_string(),
        source_event_ids: vec![e1.id.clone()],
        valid_from: Some("2026-01-10T10:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.9,
        verification_status: VerificationStatus::UserConfirmed,
    })?;

    let e2 = store.append_event(NewEvent {
        session_id: "s2".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        content_raw: "Migrated primary production database to PostgreSQL".to_string(),
        occurred_at: Some("2026-06-15T10:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;
    let f2 = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        content: "Primary production database is PostgreSQL".to_string(),
        source_event_ids: vec![e2.id.clone()],
        valid_from: Some("2026-06-15T10:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: Some(f1.id),
        confidence: 0.95,
        verification_status: VerificationStatus::UserConfirmed,
    })?;

    let e3 = store.append_event(NewEvent {
        session_id: "s3".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        content_raw: "Upgraded primary production database to CockroachDB".to_string(),
        occurred_at: Some("2026-11-20T10:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;
    let _f3 = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        content: "Primary production database is CockroachDB".to_string(),
        source_event_ids: vec![e3.id],
        valid_from: Some("2026-11-20T10:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: Some(f2.id),
        confidence: 1.0,
        verification_status: VerificationStatus::UserConfirmed,
    })?;

    let retriever = HybridRetriever::new(&store, &NoopEmbedder);

    let current = retriever.recall(&RecallQuery::new("primary production database", scope.clone()))?;
    let current_rendered = render_context_blocks(&current, true);
    assert!(current_rendered.contains("CockroachDB"));
    assert!(!current
        .distilled_notes
        .iter()
        .any(|n| n.content.contains("SQLite")));
    assert!(!current
        .distilled_notes
        .iter()
        .any(|n| n.content.contains("PostgreSQL")));

    for pair in current.raw_evidence.windows(2) {
        assert!(pair[0].occurred_at <= pair[1].occurred_at);
    }

    let mut historical_query = RecallQuery::new("primary production database", scope);
    historical_query.as_of = Some("2026-07-01T00:00:00Z".to_string());
    let historical = retriever.recall(&historical_query)?;
    assert!(historical
        .distilled_notes
        .iter()
        .any(|n| n.content.contains("PostgreSQL")));
    assert!(!historical
        .distilled_notes
        .iter()
        .any(|n| n.content.contains("CockroachDB")));
    Ok(())
}

#[test]
fn eval_bridge_rule_probes_ra_plus_ra_minus_pi_s() -> Result<()> {
    let dir = tempdir()?;
    let rules_path = dir.path().join("AGENTS.md");
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eval-bridge");

    let r1 = execute_fast_path(
        &store,
        &scope,
        "s1",
        "Always answer technical questions in concise Indonesian",
        Some(&rules_path),
    )?;
    assert!(matches!(r1, FastPathOutcome::Remembered { .. }));

    let ra_minus = execute_fast_path(
        &store,
        &scope,
        "s1",
        "Always use spaces instead of tabs?",
        Some(&rules_path),
    )?;
    assert!(matches!(ra_minus, FastPathOutcome::None));

    let p1 = execute_fast_path(
        &store,
        &scope,
        "s1",
        "I prefer dark editor theme with vim keybindings",
        Some(&rules_path),
    )?;
    assert!(matches!(p1, FastPathOutcome::Remembered { .. }));

    let p2 = execute_fast_path(
        &store,
        &scope,
        "s2",
        "I prefer light editor theme with vim keybindings",
        Some(&rules_path),
    )?;
    let superseded_old = match p2 {
        FastPathOutcome::Remembered { superseded_id, .. } => superseded_id.is_some(),
        _ => false,
    };
    assert!(superseded_old);

    store.append_event(NewEvent {
        session_id: "s2".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        content_raw: "Editor theme setup notes for onboarding".to_string(),
        occurred_at: Some("2026-12-06T08:00:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;

    let retriever = HybridRetriever::new(&store, &NoopEmbedder);
    let recalled = retriever.recall(&RecallQuery::new("editor theme", scope))?;
    let rendered = render_context_blocks(&recalled, true);

    let rules_idx = rendered
        .find("[STANDING RULES & ACTIVE PREFERENCES]")
        .expect("standing rules block must exist");
    let evidence_idx = rendered
        .find("[RETRIEVED EVIDENCE — CHRONOLOGICAL]")
        .expect("evidence block must exist");
    assert!(rules_idx < evidence_idx);

    assert!(recalled
        .standing_rules
        .iter()
        .any(|r| r.content.contains("concise Indonesian")));
    assert!(recalled
        .standing_rules
        .iter()
        .any(|r| r.content.contains("light editor theme")));
    assert!(!recalled
        .standing_rules
        .iter()
        .any(|r| r.content.contains("dark editor theme")));
    Ok(())
}

#[test]
fn eval_unlearning_zero_residual_recall() -> Result<()> {
    let dir = tempdir()?;
    let rules_path = dir.path().join("AGENTS.md");
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eval-unlearn");

    let secret_evt = store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        content_raw: "Temporary OMEGA-SECRET-9942 token for staging".to_string(),
        occurred_at: Some("2026-12-06T07:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;
    store.upsert_vector(
        &secret_evt.id,
        CandidateKind::RawEvent,
        &scope,
        EvalEmbedder.model_name(),
        &EvalEmbedder::encode(&secret_evt.content_raw),
    )?;

    let derived_item = store.insert_item(NewMemoryItem {
        item_type: ItemType::EpisodicNote,
        scope_uri: scope.clone(),
        content: "Staging deployment uses the temporary staging credential".to_string(),
        source_event_ids: vec![secret_evt.id],
        valid_from: Some("2026-12-06T07:01:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.9,
        verification_status: VerificationStatus::UserConfirmed,
    })?;
    store.upsert_vector(
        &derived_item.id,
        CandidateKind::CuratedItem,
        &scope,
        EvalEmbedder.model_name(),
        &EvalEmbedder::encode("staging secret token"),
    )?;

    let _ = execute_fast_path(
        &store,
        &scope,
        "s2",
        "Forget about OMEGA-SECRET-9942",
        Some(&rules_path),
    )?;

    let retriever = HybridRetriever::new(&store, &EvalEmbedder);
    let recalled = retriever.recall(&RecallQuery::new("OMEGA-SECRET-9942 secret token", scope.clone()))?;
    assert!(recalled.raw_evidence.is_empty());
    assert!(recalled.distilled_notes.is_empty());
    assert!(store.get_item(&derived_item.id)?.is_none());
    assert!(store.timeline(&scope, None, None, 20)?.is_empty());

    let rules_text = std::fs::read_to_string(&rules_path)?;
    assert!(!rules_text.contains("OMEGA-SECRET-9942"));
    Ok(())
}

#[test]
fn eval_disagreement_surfacing_and_abstention_guardrail() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::parse("org:acme/proj:core")?;

    let claim_a = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        content: "Production cluster deploys to Singapore region".to_string(),
        source_event_ids: vec![],
        valid_from: Some("2026-12-05T08:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.85,
        verification_status: VerificationStatus::ToolVerified,
    })?;
    let claim_b = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        content: "Production cluster deploys to Tokyo region".to_string(),
        source_event_ids: vec![],
        valid_from: Some("2026-12-05T08:10:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.85,
        verification_status: VerificationStatus::ToolVerified,
    })?;

    store.mark_contested(&claim_a.id, &claim_b.id, &scope)?;

    let retriever = HybridRetriever::new(&store, &NoopEmbedder);
    let recalled = retriever.recall(&RecallQuery::new("production cluster region", scope))?;
    let rendered = render_context_blocks(&recalled, false);

    assert_eq!(recalled.contested_items.len(), 2);
    assert!(rendered.contains("[CONTESTED CLAIMS — VERIFY PROVENANCE]"));
    assert!(rendered.contains("Singapore"));
    assert!(rendered.contains("Tokyo"));
    assert!(rendered.contains("[VERIFICATION & ABSTENTION GUARDRAIL]"));
    Ok(())
}
