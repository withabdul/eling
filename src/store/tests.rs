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
