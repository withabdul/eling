use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

use crate::core::chunking::{chunk_event_content, format_fts_date_tokens};
use crate::core::domain::{ActorRole, CandidateKind, ScopeUri};
use crate::core::error::Result;
use crate::store::schema::has_column;
use crate::store::MemoryStore;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MigrateDbReport {
    pub imported_events: usize,
    pub skipped_events: usize,
    pub imported_items: usize,
    pub skipped_items: usize,
    pub imported_entities: usize,
    pub imported_links: usize,
    pub imported_vectors: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScopeSummary {
    pub scope_uri: ScopeUri,
    pub space: Option<String>,
    pub event_count: usize,
    pub item_count: usize,
}

struct SourceEventRow {
    id: String,
    session_id: String,
    scope_uri: String,
    author_id: String,
    raw_role: String,
    content_raw: String,
    occurred_at: String,
    ingested_at: String,
    sha256: String,
    verification_status: String,
    consolidated_at: Option<String>,
    token_estimate: i64,
    idempotency_key: Option<String>,
}

struct SourceItemRow {
    id: String,
    item_type: String,
    scope_uri: String,
    author_id: String,
    content: String,
    source_event_ids: String,
    valid_from: String,
    valid_to: Option<String>,
    status: String,
    supersedes_id: Option<String>,
    confidence: f64,
    reinforcement_count: i64,
    last_accessed_at: Option<String>,
    created_at: String,
    verification_status: String,
}

struct SourceVectorRow {
    record_id: String,
    record_kind: String,
    scope_uri: String,
    model_name: String,
    dims: i64,
    vector: Vec<u8>,
    updated_at: String,
}

struct SourceChunkVectorRow {
    record_id: String,
    chunk_index: i64,
    record_kind: String,
    scope_uri: String,
    model_name: String,
    dims: i64,
    vector: Vec<u8>,
    is_user_chunk: i64,
    updated_at: String,
}

impl MemoryStore {
    pub fn list_scopes(&self) -> Result<Vec<ScopeSummary>> {
        let mut counts: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT scope_uri, COUNT(*) FROM memory_events GROUP BY scope_uri")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (scope, count) = row?;
                counts.entry(scope).or_default().0 = count.max(0) as usize;
            }
        }
        {
            let mut stmt = self.conn.prepare(
                "SELECT scope_uri, COUNT(*) FROM memory_items WHERE status != 'deleted' GROUP BY scope_uri",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (scope, count) = row?;
                counts.entry(scope).or_default().1 = count.max(0) as usize;
            }
        }

        let mut summaries = Vec::with_capacity(counts.len());
        for (raw, (event_count, item_count)) in counts {
            if let Ok(scope_uri) = ScopeUri::parse(&raw) {
                let space = scope_uri.space_name().map(ToString::to_string);
                summaries.push(ScopeSummary {
                    scope_uri,
                    space,
                    event_count,
                    item_count,
                });
            }
        }
        Ok(summaries)
    }

    pub fn import_from_db(
        &self,
        source_path: &Path,
        rewrite_legacy_personal: bool,
    ) -> Result<MigrateDbReport> {
        let src = Connection::open_with_flags(source_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut report = MigrateDbReport::default();
        let tx = self.conn.unchecked_transaction()?;

        if table_exists(&src, "memory_events")? {
            import_events(&src, &tx, rewrite_legacy_personal, &mut report)?;
        }
        if table_exists(&src, "memory_items")? {
            import_items(&src, &tx, rewrite_legacy_personal, &mut report)?;
        }
        if table_exists(&src, "memory_entities")? {
            import_entities(&src, &tx, rewrite_legacy_personal, &mut report)?;
        }
        if table_exists(&src, "memory_links")? {
            import_links(&src, &tx, rewrite_legacy_personal, &mut report)?;
        }
        if table_exists(&src, "memory_vectors")? {
            import_vectors(&src, &tx, rewrite_legacy_personal, &mut report)?;
        }
        if table_exists(&src, "memory_chunk_vectors")? {
            import_chunk_vectors(&src, &tx, rewrite_legacy_personal, &mut report)?;
        }

        tx.commit()?;
        Ok(report)
    }
}

fn table_exists(conn: &Connection, table: &str) -> Result<bool> {
    let found: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
            params![table],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found.is_some())
}

fn import_events(
    src: &Connection,
    tx: &Transaction<'_>,
    rewrite_legacy_personal: bool,
    report: &mut MigrateDbReport,
) -> Result<()> {
    let src_has_actor_role = has_column(src, "memory_events", "actor_role")?;
    let event_sql = if src_has_actor_role {
        "SELECT id, session_id, scope_uri, author_id, actor_role, content_raw,
                occurred_at, ingested_at, sha256, verification_status,
                consolidated_at, token_estimate, idempotency_key
         FROM memory_events
         ORDER BY seq_no ASC"
    } else {
        "SELECT id, session_id, scope_uri, author_id, author_id, content_raw,
                occurred_at, ingested_at, sha256, verification_status,
                consolidated_at, token_estimate, idempotency_key
         FROM memory_events
         ORDER BY seq_no ASC"
    };

    let mut stmt = src.prepare(event_sql)?;
    let rows = stmt.query_map([], |row| {
        Ok(SourceEventRow {
            id: row.get(0)?,
            session_id: row.get(1)?,
            scope_uri: row.get(2)?,
            author_id: row.get(3)?,
            raw_role: row.get(4)?,
            content_raw: row.get(5)?,
            occurred_at: row.get(6)?,
            ingested_at: row.get(7)?,
            sha256: row.get(8)?,
            verification_status: row.get(9)?,
            consolidated_at: row.get(10)?,
            token_estimate: row.get(11)?,
            idempotency_key: row.get(12)?,
        })
    })?;

    for row in rows {
        let evt = row?;
        let scope_uri = rewrite_scope(&evt.scope_uri, rewrite_legacy_personal);
        let exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM memory_events
                 WHERE id = ?1
                    OR (idempotency_key IS NOT NULL AND idempotency_key = ?2)
                    OR (scope_uri = ?3 AND sha256 = ?4 AND occurred_at = ?5)
                 LIMIT 1",
                params![
                    evt.id,
                    evt.idempotency_key,
                    scope_uri,
                    evt.sha256,
                    evt.occurred_at
                ],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_some() {
            report.skipped_events += 1;
            continue;
        }

        let actor_role = if src_has_actor_role {
            ActorRole::parse(&evt.raw_role)
        } else {
            ActorRole::from_legacy_author(&evt.author_id)
        };

        tx.execute(
            "INSERT INTO memory_events (
                id, session_id, scope_uri, author_id, actor_role, content_raw,
                occurred_at, ingested_at, sha256, verification_status,
                consolidated_at, token_estimate, idempotency_key
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                evt.id,
                evt.session_id,
                scope_uri,
                evt.author_id,
                actor_role.as_str(),
                evt.content_raw,
                evt.occurred_at,
                evt.ingested_at,
                evt.sha256,
                evt.verification_status,
                evt.consolidated_at,
                evt.token_estimate,
                evt.idempotency_key,
            ],
        )?;

        let date_tokens = format_fts_date_tokens(&evt.occurred_at);
        let fts_content = if date_tokens.is_empty() {
            evt.content_raw.clone()
        } else {
            format!("{}\n{date_tokens}", evt.content_raw)
        };
        tx.execute(
            "INSERT INTO fts_memories (record_id, record_kind, scope_uri, content)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                evt.id,
                CandidateKind::RawEvent.as_str(),
                scope_uri,
                fts_content
            ],
        )?;

        let is_user_role =
            actor_role == ActorRole::User && !evt.author_id.eq_ignore_ascii_case("session");
        for chunk in chunk_event_content(&evt.content_raw, Some(&evt.occurred_at)) {
            let is_user_chunk = chunk.is_user_digest || is_user_role;
            tx.execute(
                "INSERT INTO fts_chunks (
                    record_id, chunk_index, record_kind, scope_uri, is_user_chunk, content
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    evt.id,
                    chunk.chunk_index as i64,
                    CandidateKind::RawEvent.as_str(),
                    scope_uri,
                    i64::from(is_user_chunk),
                    chunk.fts_text,
                ],
            )?;
        }

        report.imported_events += 1;
    }
    Ok(())
}

fn import_items(
    src: &Connection,
    tx: &Transaction<'_>,
    rewrite_legacy_personal: bool,
    report: &mut MigrateDbReport,
) -> Result<()> {
    let src_has_item_author = has_column(src, "memory_items", "author_id")?;
    let item_sql = if src_has_item_author {
        "SELECT id, item_type, scope_uri, author_id, content, source_event_ids,
                valid_from, valid_to, status, supersedes_id, confidence,
                reinforcement_count, last_accessed_at, created_at, verification_status
         FROM memory_items"
    } else {
        "SELECT id, item_type, scope_uri, 'me', content, source_event_ids,
                valid_from, valid_to, status, supersedes_id, confidence,
                reinforcement_count, last_accessed_at, created_at, verification_status
         FROM memory_items"
    };

    let mut stmt = src.prepare(item_sql)?;
    let rows = stmt.query_map([], |row| {
        Ok(SourceItemRow {
            id: row.get(0)?,
            item_type: row.get(1)?,
            scope_uri: row.get(2)?,
            author_id: row.get(3)?,
            content: row.get(4)?,
            source_event_ids: row.get(5)?,
            valid_from: row.get(6)?,
            valid_to: row.get(7)?,
            status: row.get(8)?,
            supersedes_id: row.get(9)?,
            confidence: row.get(10)?,
            reinforcement_count: row.get(11)?,
            last_accessed_at: row.get(12)?,
            created_at: row.get(13)?,
            verification_status: row.get(14)?,
        })
    })?;

    for row in rows {
        let item = row?;
        let exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM memory_items WHERE id = ?1 LIMIT 1",
                params![item.id],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_some() {
            report.skipped_items += 1;
            continue;
        }

        let scope_uri = rewrite_scope(&item.scope_uri, rewrite_legacy_personal);
        tx.execute(
            "INSERT INTO memory_items (
                id, item_type, scope_uri, author_id, content, source_event_ids,
                valid_from, valid_to, status, supersedes_id, confidence,
                reinforcement_count, last_accessed_at, created_at, verification_status
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                item.id,
                item.item_type,
                scope_uri,
                item.author_id,
                item.content,
                item.source_event_ids,
                item.valid_from,
                item.valid_to,
                item.status,
                item.supersedes_id,
                item.confidence,
                item.reinforcement_count,
                item.last_accessed_at,
                item.created_at,
                item.verification_status,
            ],
        )?;

        tx.execute(
            "INSERT INTO fts_memories (record_id, record_kind, scope_uri, content)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                item.id,
                CandidateKind::CuratedItem.as_str(),
                scope_uri,
                item.content
            ],
        )?;
        report.imported_items += 1;
    }
    Ok(())
}

fn import_entities(
    src: &Connection,
    tx: &Transaction<'_>,
    rewrite_legacy_personal: bool,
    report: &mut MigrateDbReport,
) -> Result<()> {
    let mut stmt =
        src.prepare("SELECT id, name, entity_type, scope_uri, created_at FROM memory_entities")?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
        ))
    })?;
    for row in rows {
        let (id, name, entity_type, raw_scope, created_at) = row?;
        let scope_uri = rewrite_scope(&raw_scope, rewrite_legacy_personal);
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO memory_entities (id, name, entity_type, scope_uri, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, name, entity_type, scope_uri, created_at],
        )?;
        report.imported_entities += inserted;
    }
    Ok(())
}

fn import_links(
    src: &Connection,
    tx: &Transaction<'_>,
    rewrite_legacy_personal: bool,
    report: &mut MigrateDbReport,
) -> Result<()> {
    let mut stmt = src.prepare(
        "SELECT id, source_id, target_id, relation, scope_uri, created_at FROM memory_links",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
        ))
    })?;
    for row in rows {
        let (id, source_id, target_id, relation, raw_scope, created_at) = row?;
        let scope_uri = rewrite_scope(&raw_scope, rewrite_legacy_personal);
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO memory_links (id, source_id, target_id, relation, scope_uri, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, source_id, target_id, relation, scope_uri, created_at],
        )?;
        report.imported_links += inserted;
    }
    Ok(())
}

fn import_vectors(
    src: &Connection,
    tx: &Transaction<'_>,
    rewrite_legacy_personal: bool,
    report: &mut MigrateDbReport,
) -> Result<()> {
    let mut stmt = src.prepare(
        "SELECT record_id, record_kind, scope_uri, model_name, dims, vector, updated_at
         FROM memory_vectors",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(SourceVectorRow {
            record_id: row.get(0)?,
            record_kind: row.get(1)?,
            scope_uri: row.get(2)?,
            model_name: row.get(3)?,
            dims: row.get(4)?,
            vector: row.get(5)?,
            updated_at: row.get(6)?,
        })
    })?;
    for row in rows {
        let vec_row = row?;
        let scope_uri = rewrite_scope(&vec_row.scope_uri, rewrite_legacy_personal);
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO memory_vectors (
                record_id, record_kind, scope_uri, model_name, dims, vector, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                vec_row.record_id,
                vec_row.record_kind,
                scope_uri,
                vec_row.model_name,
                vec_row.dims,
                vec_row.vector,
                vec_row.updated_at,
            ],
        )?;
        report.imported_vectors += inserted;
    }
    Ok(())
}

fn import_chunk_vectors(
    src: &Connection,
    tx: &Transaction<'_>,
    rewrite_legacy_personal: bool,
    report: &mut MigrateDbReport,
) -> Result<()> {
    let mut stmt = src.prepare(
        "SELECT record_id, chunk_index, record_kind, scope_uri, model_name, dims, vector, is_user_chunk, updated_at
         FROM memory_chunk_vectors",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(SourceChunkVectorRow {
            record_id: row.get(0)?,
            chunk_index: row.get(1)?,
            record_kind: row.get(2)?,
            scope_uri: row.get(3)?,
            model_name: row.get(4)?,
            dims: row.get(5)?,
            vector: row.get(6)?,
            is_user_chunk: row.get(7)?,
            updated_at: row.get(8)?,
        })
    })?;
    for row in rows {
        let vec_row = row?;
        let scope_uri = rewrite_scope(&vec_row.scope_uri, rewrite_legacy_personal);
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO memory_chunk_vectors (
                record_id, chunk_index, record_kind, scope_uri, model_name, dims, vector, is_user_chunk, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                vec_row.record_id,
                vec_row.chunk_index,
                vec_row.record_kind,
                scope_uri,
                vec_row.model_name,
                vec_row.dims,
                vec_row.vector,
                vec_row.is_user_chunk,
                vec_row.updated_at,
            ],
        )?;
        report.imported_vectors += inserted;
    }
    Ok(())
}

fn rewrite_scope(raw: &str, rewrite_legacy_personal: bool) -> String {
    if !rewrite_legacy_personal {
        return raw.to_string();
    }
    match ScopeUri::parse(raw) {
        Ok(parsed) => parsed.rewrite_legacy_personal().as_str().to_string(),
        Err(_) => raw.to_string(),
    }
}
