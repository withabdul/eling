use tempfile::tempdir;

use eling::core::domain::{
    ActorRole, CandidateKind, ItemType, NewEvent, NewMemoryItem, RecallQuery, ScopeUri,
    VerificationStatus,
};
use eling::core::error::Result;
use eling::core::fast_path::{execute_fast_path, FastPathOutcome};
use eling::http::embedder::{Embedder, NoopEmbedder};
use eling::retrieval::{render_context_blocks, HybridRetriever};
use eling::store::MemoryStore;

use crate::EVAL_EMBEDDER;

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
        actor_role: ActorRole::User,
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
        actor_role: ActorRole::User,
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
        author_id: "me".to_string(),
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
