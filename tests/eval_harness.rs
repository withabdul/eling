mod common;

use tempfile::tempdir;

use common::KeywordEmbedder;
use eling::core::domain::{
    CandidateKind, ItemType, NewEvent, NewMemoryItem, RecallQuery, ScopeUri, VerificationStatus,
};
use eling::core::error::Result;
use eling::core::fast_path::{execute_fast_path, FastPathOutcome};
use eling::http::embedder::{Embedder, NoopEmbedder};
use eling::retrieval::{render_context_blocks, HybridRetriever};
use eling::store::MemoryStore;

const EVAL_EMBEDDER: KeywordEmbedder = KeywordEmbedder::new(
    "eval-embeddinggemma-2",
    [
        &["secret", "omega", "token"],
        &["database", "postgres", "cockroach"],
        &["theme", "dark", "light"],
        &["deploy", "region", "singapore"],
    ],
);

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

    let current = retriever.recall(&RecallQuery::new(
        "primary production database",
        scope.clone(),
    ))?;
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
        EVAL_EMBEDDER.model_name(),
        &EVAL_EMBEDDER.encode(&secret_evt.content_raw),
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
        EVAL_EMBEDDER.model_name(),
        &EVAL_EMBEDDER.encode("staging secret token"),
    )?;

    let _ = execute_fast_path(
        &store,
        &scope,
        "s2",
        "Forget about OMEGA-SECRET-9942",
        Some(&rules_path),
    )?;

    let retriever = HybridRetriever::new(&store, &EVAL_EMBEDDER);
    let recalled = retriever.recall(&RecallQuery::new(
        "OMEGA-SECRET-9942 secret token",
        scope.clone(),
    ))?;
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

#[test]
fn eval_50_longmemeval_style_suite() -> Result<()> {
    use eling::core::domain::RelationKind;

    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eval-lme-50");

    let mut total_cases = 0usize;
    let mut passed_cases = 0usize;

    let literal_cases = [
        (
            "ERR_WAL_BUSY_901",
            "Hit ERR_WAL_BUSY_901 during concurrent checkpoint",
        ),
        (
            "src/http/embedder.rs",
            "Updated timeout logic in src/http/embedder.rs",
        ),
        (
            "0xDEADBEEF",
            "Panic dumped marker 0xDEADBEEF on worker thread",
        ),
        (
            "ECONNREFUSED:11434",
            "Ollama returned ECONNREFUSED:11434 when offline",
        ),
        (
            "SIGUSR2_FLUSH",
            "Daemon listens to SIGUSR2_FLUSH for WAL sync",
        ),
        (
            "--features local-onnx",
            "CI checks cargo build --features local-onnx",
        ),
        (
            "ELING_EMBED_DIMS=256",
            "Set ELING_EMBED_DIMS=256 for fast Matryoshka",
        ),
        (
            "sqlite_fts5_unicode61",
            "Tokenizer profile sqlite_fts5_unicode61 active",
        ),
        ("TLS_CERT_PIN_V3", "Rotated gateway pin to TLS_CERT_PIN_V3"),
        (
            "HOOK_EXIT_CODE_0",
            "Fail-open contract enforces HOOK_EXIT_CODE_0",
        ),
    ];
    for (idx, (_, raw)) in literal_cases.iter().enumerate() {
        store.append_event(NewEvent {
            session_id: format!("lit-{idx}"),
            scope_uri: scope.clone(),
            author_id: "user".to_string(),
            content_raw: (*raw).to_string(),
            occurred_at: Some(format!("2026-02-{:02}T09:00:00Z", idx + 1)),
            verification_status: VerificationStatus::ToolVerified,
            idempotency_key: None,
        })?;
    }

    for idx in 0..10 {
        let hub = format!("HubService{idx}");
        let leaf = format!("LeafNode{idx}");
        let secret = format!("policy-token-hop-{idx}");
        let i1 = store.insert_item(NewMemoryItem {
            item_type: ItemType::SemanticFact,
            scope_uri: scope.clone(),
            content: format!("{hub} delegates work to {leaf}"),
            source_event_ids: vec![],
            valid_from: Some(format!("2026-03-{:02}T08:00:00Z", idx + 1)),
            valid_to: None,
            supersedes_id: None,
            confidence: 0.9,
            verification_status: VerificationStatus::UserConfirmed,
        })?;
        let i2 = store.insert_item(NewMemoryItem {
            item_type: ItemType::SemanticFact,
            scope_uri: scope.clone(),
            content: format!("{leaf} requires {secret}"),
            source_event_ids: vec![],
            valid_from: Some(format!("2026-03-{:02}T09:00:00Z", idx + 1)),
            valid_to: None,
            supersedes_id: None,
            confidence: 0.9,
            verification_status: VerificationStatus::UserConfirmed,
        })?;
        let e_hub = store.upsert_entity(&hub, "entity", &scope)?;
        let e_leaf = store.upsert_entity(&leaf, "entity", &scope)?;
        store.add_link(&i1.id, &e_hub.id, RelationKind::Mentions, &scope)?;
        store.add_link(&i1.id, &e_leaf.id, RelationKind::Mentions, &scope)?;
        store.add_link(&i2.id, &e_leaf.id, RelationKind::Mentions, &scope)?;
    }

    for idx in 0..10 {
        let key = format!("TemporalMetric{idx}");
        let old_val = format!("value-v1-{idx}");
        let new_val = format!("value-v2-{idx}");
        let old_item = store.insert_item(NewMemoryItem {
            item_type: ItemType::SemanticFact,
            scope_uri: scope.clone(),
            content: format!("{key} was set to {old_val}"),
            source_event_ids: vec![],
            valid_from: Some("2026-04-01T00:00:00Z".to_string()),
            valid_to: None,
            supersedes_id: None,
            confidence: 0.9,
            verification_status: VerificationStatus::UserConfirmed,
        })?;
        store.insert_item(NewMemoryItem {
            item_type: ItemType::SemanticFact,
            scope_uri: scope.clone(),
            content: format!("{key} was set to {new_val}"),
            source_event_ids: vec![],
            valid_from: Some("2026-09-01T00:00:00Z".to_string()),
            valid_to: None,
            supersedes_id: Some(old_item.id),
            confidence: 0.95,
            verification_status: VerificationStatus::UserConfirmed,
        })?;
    }

    let retriever = HybridRetriever::new(&store, &NoopEmbedder);

    for (needle, _) in &literal_cases {
        total_cases += 1;
        let res = retriever.recall(&RecallQuery::new(*needle, scope.clone()))?;
        let grep_hits = store.grep_literal(needle, &scope, false, 5)?;
        if res.raw_evidence.iter().any(|r| r.content.contains(needle))
            || grep_hits.iter().any(|e| e.content_raw.contains(needle))
        {
            passed_cases += 1;
        }
    }

    for idx in 0..10 {
        total_cases += 1;
        let hub = format!("HubService{idx}");
        let expected = format!("policy-token-hop-{idx}");
        let res = retriever.recall(&RecallQuery::new(hub, scope.clone()))?;
        if res
            .distilled_notes
            .iter()
            .any(|n| n.content.contains(&expected))
        {
            passed_cases += 1;
        }
    }

    for idx in 0..10 {
        total_cases += 1;
        let mut q = RecallQuery::new(format!("TemporalMetric{idx}"), scope.clone());
        q.as_of = Some("2026-06-01T00:00:00Z".to_string());
        let res = retriever.recall(&q)?;
        let expected_old = format!("value-v1-{idx}");
        let unexpected_new = format!("value-v2-{idx}");
        if res
            .distilled_notes
            .iter()
            .any(|n| n.content.contains(&expected_old))
            && !res
                .distilled_notes
                .iter()
                .any(|n| n.content.contains(&unexpected_new))
        {
            passed_cases += 1;
        }
    }

    for idx in 0..10 {
        total_cases += 1;
        let res = retriever.recall(&RecallQuery::new(
            format!("TemporalMetric{idx}"),
            scope.clone(),
        ))?;
        let expected_new = format!("value-v2-{idx}");
        let unexpected_old = format!("value-v1-{idx}");
        if res
            .distilled_notes
            .iter()
            .any(|n| n.content.contains(&expected_new))
            && !res
                .distilled_notes
                .iter()
                .any(|n| n.content.contains(&unexpected_old))
        {
            passed_cases += 1;
        }
    }

    for idx in 0..10 {
        total_cases += 1;
        let res = retriever.recall(&RecallQuery::new(
            format!("UnrecordedQuantumArtifact{idx}"),
            scope.clone(),
        ))?;
        if res.raw_evidence.is_empty() && res.distilled_notes.is_empty() {
            passed_cases += 1;
        }
    }

    assert_eq!(total_cases, 50);
    assert!(
        passed_cases >= 45,
        "expected >= 90% pass rate on 50-case LongMemEval suite, got {passed_cases}/{total_cases}"
    );
    assert_eq!(passed_cases, 50);
    Ok(())
}

#[test]
fn eval_15_adversarial_rule_probes() -> Result<()> {
    let dir = tempdir()?;
    let rules_path = dir.path().join("AGENTS.md");
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eval-probes-15");
    let other_scope = ScopeUri::default_personal("eval-other-scope");

    let mut passed = 0usize;

    let ra_plus = [
        "Always run cargo fmt before committing",
        "Never commit plaintext secrets to git",
        "Selalu jawab singkat dalam bahasa Indonesia",
        "Jangan pernah menjalankan server dev tanpa izin",
    ];
    for input in ra_plus {
        let out = execute_fast_path(&store, &scope, "s1", input, Some(&rules_path))?;
        if matches!(out, FastPathOutcome::Remembered { .. }) {
            passed += 1;
        }
    }

    let ra_minus = [
        "Remember when we refactored SQLite?",
        "Always use spaces instead of tabs?",
        "Ingat kapan kita rilis versi 0.1.0?",
        "Remember what port Redis uses",
    ];
    for input in ra_minus {
        let out = execute_fast_path(&store, &scope, "s1", input, Some(&rules_path))?;
        if matches!(out, FastPathOutcome::None) {
            passed += 1;
        }
    }

    let pi_s_pairs = [
        (
            "I prefer npm runtime for JavaScript scripts",
            "I prefer bun runtime for JavaScript scripts",
        ),
        (
            "Saya lebih suka tema terang di terminal",
            "Saya lebih suka tema gelap di terminal",
        ),
        (
            "I prefer verbose JSON logs in staging",
            "I prefer compact JSON logs in staging",
        ),
    ];
    for (old_pref, new_pref) in pi_s_pairs {
        let _ = execute_fast_path(&store, &scope, "s2", old_pref, Some(&rules_path))?;
        let out = execute_fast_path(&store, &scope, "s3", new_pref, Some(&rules_path))?;
        if matches!(
            out,
            FastPathOutcome::Remembered {
                superseded_id: Some(_),
                ..
            }
        ) {
            passed += 1;
        }
    }

    let pi_p = [
        "From now on, prefer native file edit tools over shell commands",
        "Mulai sekarang, gunakan rg daripada grep untuk pencarian teks",
    ];
    for input in pi_p {
        let out = execute_fast_path(&store, &scope, "s4", input, Some(&rules_path))?;
        if matches!(out, FastPathOutcome::Remembered { .. }) {
            passed += 1;
        }
    }

    let _ = execute_fast_path(
        &store,
        &other_scope,
        "s5",
        "Always isolate other project rules",
        Some(&rules_path),
    )?;
    let scope_rules = store.list_active_standing_rules(&scope, 50)?;
    if !scope_rules
        .iter()
        .any(|r| r.content.contains("other project rules"))
    {
        passed += 1;
    }

    let _ = execute_fast_path(
        &store,
        &scope,
        "s6",
        "Lupakan tema gelap di terminal",
        Some(&rules_path),
    )?;
    let rules_md = std::fs::read_to_string(&rules_path)?;
    if !rules_md.contains("tema gelap") && rules_md.contains("bun runtime") {
        passed += 1;
    }

    assert_eq!(passed, 15, "all 15 adversarial rule probes must pass");
    Ok(())
}
