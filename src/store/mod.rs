mod curation;
mod events;
mod forget;
mod items;
mod migrate;
mod redact;
mod schema;
mod search;
mod state;
mod trust;

#[cfg(test)]
mod tests;

use rusqlite::{types::Type, types::Value as SqlValue, Connection};
use std::path::Path;

use crate::core::domain::{
    ActorRole, ItemStatus, ItemType, MemoryEvent, MemoryItem, ScopeUri, VerificationStatus,
};
use crate::core::error::Result;
use crate::core::redact::RedactionConfig;

pub use curation::{
    ConflictResolutionReport, ItemInspection, RejectOutcome, ReviewFilter, ReviewListMode,
};
pub use migrate::{MigrateDbReport, ScopeSummary};
pub use redact::DbRedactionReport;
pub use search::{
    build_phrase_fts_query, build_safe_fts_query, extract_quoted_spans, is_retrieval_stopword,
    ChunkVectorEntry, ScopedVectorIndex,
};
pub use state::StoreStats;

pub(crate) const EVENT_SELECT_COLS: &str = "seq_no, id, session_id, scope_uri, author_id, actor_role, content_raw, occurred_at, ingested_at, sha256, verification_status, consolidated_at, token_estimate";

pub(crate) const ITEM_SELECT_COLS: &str = "id, item_type, scope_uri, author_id, content, source_event_ids, valid_from, valid_to, status, supersedes_id, confidence, reinforcement_count, last_accessed_at, created_at, verification_status";

pub struct MemoryStore {
    pub(crate) conn: Connection,
    pub(crate) redaction: RedactionConfig,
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
        schema::migrate_schema(&conn)?;
        Ok(Self {
            conn,
            redaction: RedactionConfig::from_env(),
        })
    }

    pub fn set_redaction_config(&mut self, config: RedactionConfig) {
        self.redaction = config;
    }

    pub fn redaction_config(&self) -> &RedactionConfig {
        &self.redaction
    }

    pub fn redact_text(&self, input: &str) -> String {
        self.redaction.redact(input).text
    }
}

pub(crate) fn scope_params(scope_uri: &ScopeUri) -> (&str, String) {
    (scope_uri.as_str(), scope_uri.sql_like_pattern())
}

pub(crate) fn build_scopes_clause(
    scopes: &[ScopeUri],
    start_idx: usize,
) -> (String, Vec<SqlValue>) {
    if scopes.is_empty() {
        return ("0 = 1".to_string(), Vec::new());
    }
    let mut clauses = Vec::with_capacity(scopes.len());
    let mut values = Vec::with_capacity(scopes.len() * 2);
    for (idx, scope) in scopes.iter().enumerate() {
        let exact_pos = start_idx + idx * 2;
        let like_pos = exact_pos + 1;
        clauses.push(format!(
            "(scope_uri = ?{exact_pos} OR scope_uri LIKE ?{like_pos} ESCAPE '\\')"
        ));
        values.push(SqlValue::Text(scope.as_str().to_string()));
        values.push(SqlValue::Text(scope.sql_like_pattern()));
    }
    (format!("({})", clauses.join(" OR ")), values)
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
    let role_str: String = row.get(5)?;
    let verification_str: String = row.get(10)?;
    Ok(MemoryEvent {
        seq_no: row.get(0)?,
        id: row.get(1)?,
        session_id: row.get(2)?,
        scope_uri: parse_scope_column(3, &scope_str)?,
        author_id: row.get(4)?,
        actor_role: ActorRole::parse(&role_str),
        content_raw: row.get(6)?,
        occurred_at: row.get(7)?,
        ingested_at: row.get(8)?,
        sha256: row.get(9)?,
        verification_status: VerificationStatus::parse(&verification_str),
        consolidated_at: row.get(11)?,
        token_estimate: row.get(12)?,
    })
}

pub(crate) fn row_to_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryItem> {
    let item_type_raw: String = row.get(1)?;
    let scope_str: String = row.get(2)?;
    let sources_raw: String = row.get(5)?;
    let status_raw: String = row.get(8)?;
    let verification_raw: String = row.get(14)?;

    let item_type = ItemType::parse(&item_type_raw)
        .ok_or_else(|| invalid_column(1, format!("invalid item_type '{item_type_raw}'")))?;
    let scope_uri = parse_scope_column(2, &scope_str)?;
    let source_event_ids: Vec<String> = serde_json::from_str(&sources_raw)
        .map_err(|err| invalid_column(5, format!("invalid source_event_ids JSON: {err}")))?;
    let status = ItemStatus::parse(&status_raw)
        .ok_or_else(|| invalid_column(8, format!("invalid item status '{status_raw}'")))?;

    Ok(MemoryItem {
        id: row.get(0)?,
        item_type,
        scope_uri,
        author_id: row.get(3)?,
        content: row.get(4)?,
        source_event_ids,
        valid_from: row.get(6)?,
        valid_to: row.get(7)?,
        status,
        supersedes_id: row.get(9)?,
        confidence: row.get(10)?,
        reinforcement_count: row.get(11)?,
        last_accessed_at: row.get(12)?,
        created_at: row.get(13)?,
        verification_status: VerificationStatus::parse(&verification_raw),
    })
}
