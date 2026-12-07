mod events;
mod forget;
mod items;
mod schema;
mod search;
mod state;

#[cfg(test)]
mod tests;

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
