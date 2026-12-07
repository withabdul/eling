mod events;
mod forget;
mod items;
mod schema;
mod search;
mod state;

use rusqlite::{types::Type, Connection};
use std::path::Path;

use crate::core::domain::{
    ItemStatus, ItemType, MemoryEvent, MemoryItem, ScopeUri, VerificationStatus,
};
use crate::core::error::Result;

pub use search::{
    build_phrase_fts_query, build_safe_fts_query, extract_quoted_spans, is_retrieval_stopword,
    ChunkVectorEntry, ScopedVectorIndex,
};

pub struct MemoryStore {
    pub(crate) conn: Connection,
}

impl MemoryStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        if let Some(parent) = path.as_ref().parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        conn.execute_batch(schema::SCHEMA_SQL)?;
        Ok(Self { conn })
    }
}

pub(crate) fn scope_params(scope_uri: &ScopeUri) -> (&str, String) {
    (scope_uri.as_str(), scope_uri.sql_like_pattern())
}

fn invalid_column(col: usize, message: impl Into<String>) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        col,
        Type::Text,
        Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            message.into(),
        )),
    )
}

pub(crate) fn parse_scope_column(col: usize, raw: &str) -> rusqlite::Result<ScopeUri> {
    ScopeUri::parse(raw)
        .map_err(|err| invalid_column(col, format!("invalid scope_uri '{raw}': {err}")))
}

pub(crate) fn row_to_event(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryEvent> {
    let scope_str: String = row.get(3)?;
    let verification_str: String = row.get(9)?;
    Ok(MemoryEvent {
        seq_no: row.get(0)?,
        id: row.get(1)?,
        session_id: row.get(2)?,
        scope_uri: parse_scope_column(3, &scope_str)?,
        author_id: row.get(4)?,
        content_raw: row.get(5)?,
        occurred_at: row.get(6)?,
        ingested_at: row.get(7)?,
        sha256: row.get(8)?,
        verification_status: VerificationStatus::parse(&verification_str),
        consolidated_at: row.get(10)?,
        token_estimate: row.get(11)?,
    })
}

pub(crate) fn row_to_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryItem> {
    let item_type_raw: String = row.get(1)?;
    let scope_str: String = row.get(2)?;
    let sources_raw: String = row.get(4)?;
    let status_raw: String = row.get(7)?;
    let verification_raw: String = row.get(13)?;

    let item_type = ItemType::parse(&item_type_raw)
        .ok_or_else(|| invalid_column(1, format!("invalid item_type '{item_type_raw}'")))?;
    let scope_uri = parse_scope_column(2, &scope_str)?;
    let source_event_ids: Vec<String> = serde_json::from_str(&sources_raw)
        .map_err(|err| invalid_column(4, format!("invalid source_event_ids JSON: {err}")))?;
    let status = ItemStatus::parse(&status_raw)
        .ok_or_else(|| invalid_column(7, format!("invalid item status '{status_raw}'")))?;

    Ok(MemoryItem {
        id: row.get(0)?,
        item_type,
        scope_uri,
        content: row.get(3)?,
        source_event_ids,
        valid_from: row.get(5)?,
        valid_to: row.get(6)?,
        status,
        supersedes_id: row.get(8)?,
        confidence: row.get(9)?,
        reinforcement_count: row.get(10)?,
        last_accessed_at: row.get(11)?,
        created_at: row.get(12)?,
        verification_status: VerificationStatus::parse(&verification_raw),
    })
}

#[cfg(test)]
mod tests {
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
}
