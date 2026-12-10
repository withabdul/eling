use super::*;
use crate::core::domain::{CandidateKind, NewEvent, NewMemoryItem, RelationKind};

#[test]
fn hierarchical_scope_matches_children_without_leaking_siblings() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let parent = ScopeUri::parse("org:acme/proj:my_core")?;
    let child = ScopeUri::parse("org:acme/proj:my_core/agent:1")?;
    let underscore_sibling = ScopeUri::parse("org:acme/proj:myXcore")?;
    let prefix_sibling = ScopeUri::parse("org:acme/proj:my_core2")?;

    for (scope, content) in [
        (&parent, "Parent architecture note"),
        (&child, "Child agent architecture note"),
        (
            &underscore_sibling,
            "Unrelated underscore sibling architecture",
        ),
        (&prefix_sibling, "Unrelated prefix sibling architecture"),
    ] {
        store.append_event(NewEvent {
            session_id: "s1".to_string(),
            scope_uri: scope.clone(),
            author_id: "user".to_string(),
            actor_role: ActorRole::User,
            content_raw: content.to_string(),
            occurred_at: Some("2026-12-06T08:00:00Z".to_string()),
            verification_status: VerificationStatus::Unverified,
            idempotency_key: None,
        })?;
    }

    let events = store.timeline(&parent, None, None, 20)?;
    assert_eq!(events.len(), 2);
    assert!(events
        .iter()
        .all(|e| e.scope_uri == parent || e.scope_uri == child));

    let fts = store.search_fts("architecture", &parent, 20)?;
    assert_eq!(fts.len(), 2);
    Ok(())
}

#[test]
fn search_vectors_skips_mismatched_dimensions() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("dims-test");

    store.upsert_vector(
        "rec_3d",
        CandidateKind::RawEvent,
        &scope,
        "m1",
        &[1.0, 0.0, 0.0],
    )?;
    store.upsert_vector("rec_2d", CandidateKind::RawEvent, &scope, "m2", &[1.0, 0.0])?;

    let hits = store.search_vectors(&[1.0, 0.0, 0.0], &scope, 10)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].0, "rec_3d");
    Ok(())
}

#[test]
fn forget_matching_cleans_up_orphaned_entities() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("entity-cleanup");

    let item = store.insert_item(NewMemoryItem {
        item_type: ItemType::SemanticFact,
        scope_uri: scope.clone(),
        author_id: "me".to_string(),
        content: "SecretVault stores temporary API key".to_string(),
        source_event_ids: vec![],
        valid_from: None,
        valid_to: None,
        supersedes_id: None,
        confidence: 0.9,
        verification_status: VerificationStatus::UserConfirmed,
    })?;
    let entity = store.upsert_entity("SecretVault", "entity", &scope)?;
    store.add_link(&item.id, &entity.id, RelationKind::Mentions, &scope)?;

    let report = store.forget_matching("SecretVault", &scope)?;
    assert_eq!(report.deleted_items, 1);
    assert_eq!(report.deleted_links, 1);

    let remaining: i64 = store.conn.query_row(
        "SELECT COUNT(*) FROM memory_entities WHERE id = ?1",
        rusqlite::params![entity.id],
        |row| row.get(0),
    )?;
    assert_eq!(remaining, 0);
    Ok(())
}

#[test]
fn list_all_active_standing_rules_includes_org_and_personal_scopes() -> Result<()> {
    let store = MemoryStore::open_in_memory()?;
    let personal = ScopeUri::parse("user:me/proj:alpha")?;
    let org = ScopeUri::parse("org:acme/proj:core")?;

    store.insert_item(NewMemoryItem {
        item_type: ItemType::StandingRule,
        scope_uri: personal,
        author_id: "me".to_string(),
        content: "Personal project rule".to_string(),
        source_event_ids: vec![],
        valid_from: None,
        valid_to: None,
        supersedes_id: None,
        confidence: 1.0,
        verification_status: VerificationStatus::UserConfirmed,
    })?;
    store.insert_item(NewMemoryItem {
        item_type: ItemType::StandingRule,
        scope_uri: org,
        author_id: "me".to_string(),
        content: "Org core project rule".to_string(),
        source_event_ids: vec![],
        valid_from: None,
        valid_to: None,
        supersedes_id: None,
        confidence: 1.0,
        verification_status: VerificationStatus::UserConfirmed,
    })?;

    let all = store.list_all_active_standing_rules(50)?;
    assert_eq!(all.len(), 2);
    Ok(())
}

#[test]
fn migrate_schema_upgrades_v1_database_and_backfills_actor_role() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db_path = dir.path().join("v1.db");
    {
        let conn = Connection::open(&db_path)?;
        conn.execute_batch(
            "CREATE TABLE memory_events (
                seq_no INTEGER PRIMARY KEY AUTOINCREMENT,
                id TEXT UNIQUE NOT NULL,
                session_id TEXT NOT NULL,
                scope_uri TEXT NOT NULL,
                author_id TEXT NOT NULL,
                content_raw TEXT NOT NULL,
                occurred_at TEXT NOT NULL,
                ingested_at TEXT NOT NULL,
                sha256 TEXT NOT NULL,
                verification_status TEXT NOT NULL,
                consolidated_at TEXT,
                token_estimate INTEGER NOT NULL DEFAULT 0,
                idempotency_key TEXT UNIQUE
             );
             CREATE TABLE memory_items (
                id TEXT PRIMARY KEY,
                item_type TEXT NOT NULL,
                scope_uri TEXT NOT NULL,
                content TEXT NOT NULL,
                source_event_ids TEXT NOT NULL,
                valid_from TEXT NOT NULL,
                valid_to TEXT,
                status TEXT NOT NULL,
                supersedes_id TEXT,
                confidence REAL NOT NULL,
                reinforcement_count INTEGER NOT NULL DEFAULT 0,
                last_accessed_at TEXT,
                created_at TEXT NOT NULL,
                verification_status TEXT NOT NULL
             );
             INSERT INTO memory_events (
                id, session_id, scope_uri, author_id, content_raw,
                occurred_at, ingested_at, sha256, verification_status, token_estimate
             ) VALUES (
                'evt_v1', 's1', 'user:me/proj:eling', 'assistant', 'Legacy assistant reply',
                '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', 'deadbeef', 'unverified', 5
             );
             INSERT INTO memory_items (
                id, item_type, scope_uri, content, source_event_ids,
                valid_from, valid_to, status, supersedes_id, confidence,
                reinforcement_count, last_accessed_at, created_at, verification_status
             ) VALUES (
                'itm_v1', 'standing_rule', 'user:me/proj:eling', 'Legacy rule', '[\"evt_v1\"]',
                '2026-12-01T00:00:00Z', NULL, 'active', NULL, 1.0,
                0, NULL, '2026-12-01T00:00:00Z', 'user_confirmed'
             );",
        )?;
    }

    let store = MemoryStore::open(&db_path)?;
    let evt = store.get_event("evt_v1")?.expect("migrated event exists");
    assert_eq!(evt.actor_role, ActorRole::Assistant);
    assert_eq!(evt.author_id, "assistant");

    let item = store.get_item("itm_v1")?.expect("migrated item exists");
    assert_eq!(item.author_id, "me");
    Ok(())
}

#[test]
fn concurrent_lease_acquisition_serializes_cleanly_and_supports_renewal() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db_path = dir.path().join("lease.db");
    let _init = MemoryStore::open(&db_path)?;

    let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
    let mut handles = Vec::new();
    for idx in 0..4u32 {
        let path = db_path.clone();
        let b = std::sync::Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || -> Result<bool> {
            let store = MemoryStore::open(&path)?;
            b.wait();
            store.try_acquire_lease("sleep_consolidator", 1000 + idx, 180, |_| true)
        }));
    }

    let mut acquired = 0usize;
    for handle in handles {
        if handle.join().expect("thread joined")? {
            acquired += 1;
        }
    }
    assert_eq!(acquired, 1);

    let store = MemoryStore::open(&db_path)?;
    assert!(store.try_acquire_lease("renew_key", 42, 60, |_| true)?);
    assert!(store.renew_lease("renew_key", 42, 180)?);
    assert!(!store.renew_lease("renew_key", 99, 180)?);
    Ok(())
}

#[test]
fn write_path_and_existing_db_redaction_scrub_secrets_and_fts() -> Result<()> {
    let mut store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::parse("space:personal/proj:sec")?;

    let evt = store.append_event(NewEvent {
        session_id: "s1".to_string(),
        scope_uri: scope.clone(),
        author_id: "me".to_string(),
        actor_role: ActorRole::User,
        content_raw: "DB_PASS=superSecret123 postgres://admin:dbPass99@localhost:5432/app"
            .to_string(),
        occurred_at: None,
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;
    assert_eq!(
        evt.content_raw,
        "DB_PASS=[REDACTED:env_secret] postgres://admin:[REDACTED:connection_string]@localhost:5432/app"
    );

    store.set_redaction_config(RedactionConfig::disabled());
    let raw_evt = store.append_event(NewEvent {
        session_id: "s2".to_string(),
        scope_uri: scope.clone(),
        author_id: "me".to_string(),
        actor_role: ActorRole::User,
        content_raw: "API_KEY=legacySecret999".to_string(),
        occurred_at: None,
        verification_status: VerificationStatus::Unverified,
        idempotency_key: None,
    })?;
    let raw_item = store.insert_item(NewMemoryItem {
        item_type: ItemType::StandingRule,
        scope_uri: scope.clone(),
        author_id: "me".to_string(),
        content: "Always pass Bearer tok_legacy_1234567890".to_string(),
        source_event_ids: vec![raw_evt.id.clone()],
        valid_from: None,
        valid_to: None,
        supersedes_id: None,
        confidence: 1.0,
        verification_status: VerificationStatus::UserConfirmed,
    })?;
    assert!(raw_evt.content_raw.contains("legacySecret999"));
    assert!(raw_item.content.contains("tok_legacy_1234567890"));

    let cfg = RedactionConfig::default();
    let dry = store.redact_existing(Some(std::slice::from_ref(&scope)), false, &cfg)?;
    assert!(dry.dry_run);
    assert_eq!(dry.redacted_events, 1);
    assert_eq!(dry.redacted_items, 1);
    assert!(store
        .get_event(&raw_evt.id)?
        .unwrap()
        .content_raw
        .contains("legacySecret999"));

    let applied = store.redact_existing(Some(std::slice::from_ref(&scope)), true, &cfg)?;
    assert!(!applied.dry_run);
    assert_eq!(applied.redacted_events, 1);
    assert_eq!(applied.redacted_items, 1);
    assert_eq!(
        store.get_event(&raw_evt.id)?.unwrap().content_raw,
        "API_KEY=[REDACTED:env_secret]"
    );
    assert_eq!(
        store.get_item(&raw_item.id)?.unwrap().content,
        "Always pass Bearer [REDACTED:auth_header]"
    );
    assert!(store.search_fts("legacySecret999", &scope, 10)?.is_empty());
    Ok(())
}
