use tempfile::tempdir;

use eling::core::domain::{
    ActorRole, ItemStatus, ItemType, NewEvent, NewMemoryItem, ScopeUri, VerificationStatus,
};
use eling::core::error::Result;
use eling::core::fast_path::{
    detect_directive, execute_fast_path, FastPathDirective, FastPathOutcome,
};
use eling::store::MemoryStore;

#[test]
fn store_appends_verbatim_events_with_sha256_and_idempotency() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");

    let first = store.append_event(NewEvent {
        session_id: "sess-1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Use SQLite WAL mode for local persistence.".to_string(),
        occurred_at: Some("2026-12-06T08:00:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: Some("idem-1".to_string()),
    })?;

    let duplicate = store.append_event(NewEvent {
        session_id: "sess-1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Use SQLite WAL mode for local persistence.".to_string(),
        occurred_at: Some("2026-12-06T08:00:00Z".to_string()),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: Some("idem-1".to_string()),
    })?;

    assert_eq!(first.id, duplicate.id);
    assert_eq!(first.seq_no, duplicate.seq_no);
    assert_eq!(first.sha256.len(), 64);

    let timeline = store.timeline(&scope, None, None, 10)?;
    assert_eq!(timeline.len(), 1);
    Ok(())
}

#[test]
fn store_enforces_verifier_gate_on_procedural_skills() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");

    let unverified = store.insert_item(NewMemoryItem {
        item_type: ItemType::ProceduralSkill,
        scope_uri: scope.clone(),
        author_id: "me".to_string(),
        content: "Run cargo test with --all-targets".to_string(),
        source_event_ids: vec![],
        valid_from: None,
        valid_to: None,
        supersedes_id: None,
        confidence: 0.9,
        verification_status: VerificationStatus::Unverified,
    });
    assert!(unverified.is_err());

    let verified = store.insert_item(NewMemoryItem {
        item_type: ItemType::ProceduralSkill,
        scope_uri: scope,
        author_id: "me".to_string(),
        content: "Run cargo test with --all-targets".to_string(),
        source_event_ids: vec![],
        valid_from: None,
        valid_to: None,
        supersedes_id: None,
        confidence: 0.95,
        verification_status: VerificationStatus::ToolVerified,
    })?;
    assert_eq!(verified.status, ItemStatus::Active);
    Ok(())
}

#[test]
fn store_resolves_supersedes_chain_and_repairs_stale_lineage() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("eling");

    let evt_old = store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "Our API port is 8080".to_string(),
        occurred_at: Some("2026-12-01T10:00:00Z".to_string()),
        verification_status: VerificationStatus::UserConfirmed,
        idempotency_key: None,
    })?;

    let old_fact = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        author_id: "me".to_string(),
        content: "API port is 8080".to_string(),
        source_event_ids: vec![evt_old.id.clone()],
        valid_from: Some("2026-12-01T10:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.9,
        verification_status: VerificationStatus::UserConfirmed,
    })?;

    let derived_note = store.insert_item(NewMemoryItem {
        item_type: ItemType::EpisodicNote,
        scope_uri: scope.clone(),
        author_id: "me".to_string(),
        content: "Configure nginx upstream to localhost:8080".to_string(),
        source_event_ids: vec![evt_old.id.clone()],
        valid_from: Some("2026-12-01T10:05:00Z".to_string()),
        valid_to: None,
        supersedes_id: None,
        confidence: 0.8,
        verification_status: VerificationStatus::Unverified,
    })?;

    let new_fact = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope,
        author_id: "me".to_string(),
        content: "API port is 9090".to_string(),
        source_event_ids: vec![],
        valid_from: Some("2026-12-05T10:00:00Z".to_string()),
        valid_to: None,
        supersedes_id: Some(old_fact.id.clone()),
        confidence: 1.0,
        verification_status: VerificationStatus::UserConfirmed,
    })?;

    let repaired = store.repair_stale_descendants(&evt_old.id)?;
    assert_eq!(repaired, 1);

    let fetched_old = store.get_item(&old_fact.id)?.expect("old item exists");
    let fetched_derived = store
        .get_item(&derived_note.id)?
        .expect("derived item exists");
    let fetched_new = store.get_item(&new_fact.id)?.expect("new item exists");

    assert_eq!(fetched_old.status, ItemStatus::Superseded);
    assert_eq!(
        fetched_old.valid_to.as_deref(),
        Some("2026-12-05T10:00:00Z")
    );
    assert_eq!(fetched_derived.status, ItemStatus::Superseded);
    assert_eq!(fetched_new.status, ItemStatus::Active);
    Ok(())
}

#[test]
fn fast_path_handles_multilingual_remember_forget_and_preserves_other_scopes() -> Result<()> {
    let dir = tempdir()?;
    let rules_path = dir.path().join("rules").join("AGENTS.md");
    let store = MemoryStore::open_in_memory()?;
    let scope_eling = ScopeUri::default_personal("eling");
    let scope_org = ScopeUri::parse("org:acme/proj:core")?;

    assert_eq!(
        detect_directive("Remember when we deployed yesterday?"),
        FastPathDirective::None
    );

    let org_outcome = execute_fast_path(
        &store,
        &scope_org,
        "s0",
        "Always sign release artifacts with Sigstore",
        Some(&rules_path),
    )?;
    assert!(matches!(org_outcome, FastPathOutcome::Remembered { .. }));

    let outcome = execute_fast_path(
        &store,
        &scope_eling,
        "s1",
        "Always run builds on GitHub CI instead of local machine",
        Some(&rules_path),
    )?;
    assert!(matches!(outcome, FastPathOutcome::Remembered { .. }));

    let rules_content = std::fs::read_to_string(&rules_path)?;
    assert!(rules_content.contains("Always run builds on GitHub CI"));
    assert!(rules_content.contains("Always sign release artifacts with Sigstore"));
    assert!(rules_content.len() <= 20_000);

    let forget_outcome = execute_fast_path(
        &store,
        &scope_eling,
        "s1",
        "Lupakan GitHub CI",
        Some(&rules_path),
    )?;
    assert!(matches!(forget_outcome, FastPathOutcome::Forgotten { .. }));

    let updated_rules = std::fs::read_to_string(&rules_path)?;
    assert!(!updated_rules.contains("GitHub CI"));
    assert!(updated_rules.contains("Always sign release artifacts with Sigstore"));
    Ok(())
}

#[test]
fn store_imports_legacy_plugin_db_with_scope_rewrite_and_idempotent_dedupe() -> Result<()> {
    let dir = tempdir()?;
    let legacy_path = dir.path().join("legacy.db");
    let central_path = dir.path().join("central.db");

    {
        let legacy = MemoryStore::open(&legacy_path)?;
        let legacy_scope = ScopeUri::parse("user:me/proj:eling")?;
        let evt = legacy.append_event(NewEvent {
            session_id: "s-leg".to_string(),
            scope_uri: legacy_scope.clone(),
            author_id: "abdul".to_string(),
            actor_role: ActorRole::User,
            content_raw: "Legacy plugin note before centralization".to_string(),
            occurred_at: Some("2026-12-01T08:00:00Z".to_string()),
            verification_status: VerificationStatus::UserConfirmed,
            idempotency_key: Some("leg-1".to_string()),
        })?;
        legacy.insert_item(NewMemoryItem {
            item_type: ItemType::StandingRule,
            scope_uri: legacy_scope,
            author_id: "abdul".to_string(),
            content: "Always use bun runtime".to_string(),
            source_event_ids: vec![evt.id],
            valid_from: Some("2026-12-01T08:00:00Z".to_string()),
            valid_to: None,
            supersedes_id: None,
            confidence: 1.0,
            verification_status: VerificationStatus::UserConfirmed,
        })?;
    }

    let central = MemoryStore::open(&central_path)?;
    let first_import = central.import_from_db(&legacy_path, true)?;
    assert_eq!(first_import.imported_events, 1);
    assert_eq!(first_import.imported_items, 1);

    let second_import = central.import_from_db(&legacy_path, true)?;
    assert_eq!(second_import.imported_events, 0);
    assert_eq!(second_import.skipped_events, 1);
    assert_eq!(second_import.imported_items, 0);
    assert_eq!(second_import.skipped_items, 1);

    let personal = ScopeUri::for_space("personal", "eling");
    let events = central.timeline(&personal, None, None, 10)?;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].author_id, "abdul");

    let scopes = central.list_scopes()?;
    assert_eq!(scopes.len(), 1);
    assert_eq!(scopes[0].scope_uri, personal);
    assert_eq!(scopes[0].space.as_deref(), Some("personal"));
    assert_eq!(scopes[0].event_count, 1);
    assert_eq!(scopes[0].item_count, 1);
    Ok(())
}
