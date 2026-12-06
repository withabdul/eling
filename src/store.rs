use chrono::{Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;
use std::path::Path;
use uuid::Uuid;

use crate::domain::{
    cosine_similarity, estimate_tokens, normalize_vector, now_iso8601, parse_iso8601, sha256_hex,
    CandidateKind, Entity, ForgetReport, ItemStatus, ItemType, MemoryEvent, MemoryItem, MemoryLink,
    NewEvent, NewMemoryItem, RelationKind, ScopeUri, VerificationStatus,
};
use crate::error::{ElingError, Result};

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS memory_events (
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

CREATE INDEX IF NOT EXISTS idx_events_scope_time
    ON memory_events (scope_uri, occurred_at);

CREATE INDEX IF NOT EXISTS idx_events_unconsolidated
    ON memory_events (consolidated_at, seq_no);

CREATE TABLE IF NOT EXISTS memory_items (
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

CREATE INDEX IF NOT EXISTS idx_items_scope_status
    ON memory_items (scope_uri, status, item_type);

CREATE TABLE IF NOT EXISTS memory_entities (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    entity_type TEXT NOT NULL,
    scope_uri TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE (name, scope_uri)
);

CREATE TABLE IF NOT EXISTS memory_links (
    id TEXT PRIMARY KEY,
    source_id TEXT NOT NULL,
    target_id TEXT NOT NULL,
    relation TEXT NOT NULL,
    scope_uri TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_links_source ON memory_links (source_id);
CREATE INDEX IF NOT EXISTS idx_links_target ON memory_links (target_id);

CREATE VIRTUAL TABLE IF NOT EXISTS fts_memories USING fts5(
    record_id UNINDEXED,
    record_kind UNINDEXED,
    scope_uri UNINDEXED,
    content,
    tokenize = 'unicode61'
);

CREATE TABLE IF NOT EXISTS memory_vectors (
    record_id TEXT PRIMARY KEY,
    record_kind TEXT NOT NULL,
    scope_uri TEXT NOT NULL,
    model_name TEXT NOT NULL,
    dims INTEGER NOT NULL,
    vector BLOB NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_vectors_scope ON memory_vectors (scope_uri);

CREATE TABLE IF NOT EXISTS conversation_injections (
    conversation_id TEXT NOT NULL,
    record_id TEXT NOT NULL,
    injected_at TEXT NOT NULL,
    PRIMARY KEY (conversation_id, record_id)
);

CREATE TABLE IF NOT EXISTS transcript_cursors (
    transcript_path TEXT PRIMARY KEY,
    byte_offset INTEGER NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sleep_leases (
    lease_key TEXT PRIMARY KEY,
    owner_pid INTEGER NOT NULL,
    acquired_at TEXT NOT NULL,
    expires_at TEXT NOT NULL
);
"#;

pub struct MemoryStore {
    conn: Connection,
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
        conn.execute_batch(SCHEMA_SQL)?;
        Ok(Self { conn })
    }

    pub fn append_event(&self, input: NewEvent) -> Result<MemoryEvent> {
        let content_trimmed = input.content_raw.trim();
        if content_trimmed.is_empty() {
            return Err(ElingError::InvalidInput(
                "event content cannot be empty".to_string(),
            ));
        }

        if let Some(ref key) = input.idempotency_key {
            if let Some(existing) = self.find_event_by_idempotency_key(key)? {
                return Ok(existing);
            }
        }

        let id = format!("evt_{}", Uuid::new_v4().simple());
        let ingested_at = now_iso8601();
        let occurred_at = input.occurred_at.unwrap_or_else(|| ingested_at.clone());
        let sha256 = sha256_hex(&input.content_raw);
        let token_estimate = estimate_tokens(&input.content_raw);

        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO memory_events (
                id, session_id, scope_uri, author_id, content_raw,
                occurred_at, ingested_at, sha256, verification_status,
                consolidated_at, token_estimate, idempotency_key
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, ?10, ?11)",
            params![
                id,
                input.session_id,
                input.scope_uri.as_str(),
                input.author_id,
                input.content_raw,
                occurred_at,
                ingested_at,
                sha256,
                input.verification_status.as_str(),
                token_estimate,
                input.idempotency_key,
            ],
        )?;
        let seq_no = tx.last_insert_rowid();

        tx.execute(
            "INSERT INTO fts_memories (record_id, record_kind, scope_uri, content)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                id,
                CandidateKind::RawEvent.as_str(),
                input.scope_uri.as_str(),
                input.content_raw,
            ],
        )?;
        tx.commit()?;

        Ok(MemoryEvent {
            id,
            seq_no,
            session_id: input.session_id,
            scope_uri: input.scope_uri,
            author_id: input.author_id,
            content_raw: input.content_raw,
            occurred_at,
            ingested_at,
            sha256,
            verification_status: input.verification_status,
            consolidated_at: None,
            token_estimate,
        })
    }

    fn find_event_by_idempotency_key(&self, key: &str) -> Result<Option<MemoryEvent>> {
        self.conn
            .query_row(
                "SELECT seq_no, id, session_id, scope_uri, author_id, content_raw,
                        occurred_at, ingested_at, sha256, verification_status,
                        consolidated_at, token_estimate
                 FROM memory_events WHERE idempotency_key = ?1",
                params![key],
                row_to_event,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn insert_item(&self, input: NewMemoryItem) -> Result<MemoryItem> {
        let content_trimmed = input.content.trim();
        if content_trimmed.is_empty() {
            return Err(ElingError::InvalidInput(
                "memory item content cannot be empty".to_string(),
            ));
        }

        if input.item_type == ItemType::ProceduralSkill && !input.verification_status.is_verified() {
            return Err(ElingError::InvalidInput(
                "procedural_skill requires tool_verified or user_confirmed verification"
                    .to_string(),
            ));
        }

        let id = format!("itm_{}", Uuid::new_v4().simple());
        let created_at = now_iso8601();
        let valid_from = input.valid_from.unwrap_or_else(|| created_at.clone());
        let source_json = serde_json::to_string(&input.source_event_ids)?;

        let tx = self.conn.unchecked_transaction()?;
        if let Some(ref old_id) = input.supersedes_id {
            tx.execute(
                "UPDATE memory_items
                 SET status = ?1, valid_to = COALESCE(valid_to, ?2)
                 WHERE id = ?3",
                params![ItemStatus::Superseded.as_str(), valid_from, old_id],
            )?;
            let link_id = format!("lnk_{}", Uuid::new_v4().simple());
            tx.execute(
                "INSERT INTO memory_links (id, source_id, target_id, relation, scope_uri, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    link_id,
                    id,
                    old_id,
                    RelationKind::Supersedes.as_str(),
                    input.scope_uri.as_str(),
                    created_at,
                ],
            )?;
        }

        tx.execute(
            "INSERT INTO memory_items (
                id, item_type, scope_uri, content, source_event_ids,
                valid_from, valid_to, status, supersedes_id, confidence,
                reinforcement_count, last_accessed_at, created_at, verification_status
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, NULL, ?11, ?12)",
            params![
                id,
                input.item_type.as_str(),
                input.scope_uri.as_str(),
                input.content,
                source_json,
                valid_from,
                input.valid_to,
                ItemStatus::Active.as_str(),
                input.supersedes_id,
                input.confidence,
                created_at,
                input.verification_status.as_str(),
            ],
        )?;

        tx.execute(
            "INSERT INTO fts_memories (record_id, record_kind, scope_uri, content)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                id,
                CandidateKind::CuratedItem.as_str(),
                input.scope_uri.as_str(),
                input.content,
            ],
        )?;
        tx.commit()?;

        Ok(MemoryItem {
            id,
            item_type: input.item_type,
            scope_uri: input.scope_uri,
            content: input.content,
            source_event_ids: input.source_event_ids,
            valid_from,
            valid_to: input.valid_to,
            status: ItemStatus::Active,
            supersedes_id: input.supersedes_id,
            confidence: input.confidence,
            reinforcement_count: 0,
            last_accessed_at: None,
            created_at,
            verification_status: input.verification_status,
        })
    }

    pub fn mark_contested(
        &self,
        item_a_id: &str,
        item_b_id: &str,
        scope_uri: &ScopeUri,
    ) -> Result<()> {
        let created_at = now_iso8601();
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE memory_items SET status = ?1 WHERE id IN (?2, ?3)",
            params![ItemStatus::Contested.as_str(), item_a_id, item_b_id],
        )?;
        let link_id = format!("lnk_{}", Uuid::new_v4().simple());
        tx.execute(
            "INSERT INTO memory_links (id, source_id, target_id, relation, scope_uri, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                link_id,
                item_a_id,
                item_b_id,
                RelationKind::Contradicts.as_str(),
                scope_uri.as_str(),
                created_at,
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_vector(
        &self,
        record_id: &str,
        record_kind: CandidateKind,
        scope_uri: &ScopeUri,
        model_name: &str,
        vector: &[f32],
    ) -> Result<()> {
        if vector.is_empty() {
            return Err(ElingError::Embedding("empty vector".to_string()));
        }
        let normalized = normalize_vector(vector, None);
        let bytes = encode_f32_le(&normalized);
        let updated_at = now_iso8601();
        self.conn.execute(
            "INSERT INTO memory_vectors (
                record_id, record_kind, scope_uri, model_name, dims, vector, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(record_id) DO UPDATE SET
                record_kind = excluded.record_kind,
                scope_uri = excluded.scope_uri,
                model_name = excluded.model_name,
                dims = excluded.dims,
                vector = excluded.vector,
                updated_at = excluded.updated_at",
            params![
                record_id,
                record_kind.as_str(),
                scope_uri.as_str(),
                model_name,
                normalized.len() as i64,
                bytes,
                updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn search_fts(
        &self,
        query: &str,
        scope_uri: &ScopeUri,
        limit: usize,
    ) -> Result<Vec<(String, CandidateKind, f64)>> {
        let Some(fts_expr) = build_safe_fts_query(query) else {
            return Ok(Vec::new());
        };
        let pattern = scope_uri.sql_like_pattern();
        let mut stmt = self.conn.prepare(
            "SELECT record_id, record_kind, bm25(fts_memories) AS rank_score
             FROM fts_memories
             WHERE fts_memories MATCH ?1
               AND (scope_uri = ?2 OR scope_uri LIKE ?3)
             ORDER BY rank_score ASC
             LIMIT ?4",
        )?;
        let exact = scope_uri.as_str();
        let rows = stmt.query_map(params![fts_expr, exact, pattern, limit as i64], |row| {
            let record_id: String = row.get(0)?;
            let kind_raw: String = row.get(1)?;
            let bm25_val: f64 = row.get(2)?;
            Ok((record_id, kind_raw, bm25_val))
        })?;

        let mut results = Vec::new();
        for row in rows {
            let (record_id, kind_raw, bm25_val) = row?;
            if let Some(kind) = CandidateKind::parse(&kind_raw) {
                results.push((record_id, kind, -bm25_val));
            }
        }
        Ok(results)
    }

    pub fn search_vectors(
        &self,
        query_vector: &[f32],
        scope_uri: &ScopeUri,
        limit: usize,
    ) -> Result<Vec<(String, CandidateKind, f64)>> {
        if query_vector.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let normalized_q = normalize_vector(query_vector, None);
        let pattern = scope_uri.sql_like_pattern();
        let exact = scope_uri.as_str();
        let mut stmt = self.conn.prepare(
            "SELECT record_id, record_kind, vector
             FROM memory_vectors
             WHERE scope_uri = ?1 OR scope_uri LIKE ?2",
        )?;
        let rows = stmt.query_map(params![exact, pattern], |row| {
            let record_id: String = row.get(0)?;
            let kind_raw: String = row.get(1)?;
            let blob: Vec<u8> = row.get(2)?;
            Ok((record_id, kind_raw, blob))
        })?;

        let mut scored = Vec::new();
        for row in rows {
            let (record_id, kind_raw, blob) = row?;
            let Some(kind) = CandidateKind::parse(&kind_raw) else {
                continue;
            };
            let vec_f32 = decode_f32_le(&blob);
            let sim = cosine_similarity(&normalized_q, &vec_f32);
            if sim > 0.0 {
                scored.push((record_id, kind, sim));
            }
        }
        scored.sort_by(|a, b| b.2.total_cmp(&a.2));
        scored.truncate(limit);
        Ok(scored)
    }

    pub fn list_active_standing_rules(
        &self,
        scope_uri: &ScopeUri,
        max_items: usize,
    ) -> Result<Vec<MemoryItem>> {
        let pattern = scope_uri.sql_like_pattern();
        let exact = scope_uri.as_str();
        let mut stmt = self.conn.prepare(
            "SELECT id, item_type, scope_uri, content, source_event_ids,
                    valid_from, valid_to, status, supersedes_id, confidence,
                    reinforcement_count, last_accessed_at, created_at, verification_status
             FROM memory_items
             WHERE status = 'active'
               AND item_type IN ('standing_rule', 'preference')
               AND (scope_uri = ?1 OR scope_uri LIKE ?2)
             ORDER BY
               CASE item_type WHEN 'standing_rule' THEN 0 ELSE 1 END ASC,
               reinforcement_count DESC,
               created_at DESC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![exact, pattern, max_items as i64], row_to_item)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    pub fn list_active_items_by_type(
        &self,
        scope_uri: &ScopeUri,
        item_type: ItemType,
        limit: usize,
    ) -> Result<Vec<MemoryItem>> {
        let pattern = scope_uri.sql_like_pattern();
        let exact = scope_uri.as_str();
        let mut stmt = self.conn.prepare(
            "SELECT id, item_type, scope_uri, content, source_event_ids,
                    valid_from, valid_to, status, supersedes_id, confidence,
                    reinforcement_count, last_accessed_at, created_at, verification_status
             FROM memory_items
             WHERE status = 'active'
               AND item_type = ?1
               AND (scope_uri = ?2 OR scope_uri LIKE ?3)
             ORDER BY created_at DESC
             LIMIT ?4",
        )?;
        let rows = stmt.query_map(
            params![item_type.as_str(), exact, pattern, limit as i64],
            row_to_item,
        )?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    pub fn list_unconsolidated_events(&self, limit: usize) -> Result<Vec<MemoryEvent>> {
        let mut stmt = self.conn.prepare(
            "SELECT seq_no, id, session_id, scope_uri, author_id, content_raw,
                    occurred_at, ingested_at, sha256, verification_status,
                    consolidated_at, token_estimate
             FROM memory_events
             WHERE consolidated_at IS NULL
             ORDER BY seq_no ASC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], row_to_event)?;
        let mut events = Vec::new();
        for row in rows {
            events.push(row?);
        }
        Ok(events)
    }

    pub fn unconsolidated_token_count(&self) -> Result<i64> {
        let count: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(token_estimate), 0)
             FROM memory_events
             WHERE consolidated_at IS NULL",
            [],
            |row| row.get(0),
        )?;
        Ok(count)
    }

    pub fn mark_events_consolidated(
        &self,
        event_ids: &[String],
        consolidated_at: &str,
    ) -> Result<()> {
        if event_ids.is_empty() {
            return Ok(());
        }
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE memory_events SET consolidated_at = ?1 WHERE id = ?2",
            )?;
            for id in event_ids {
                stmt.execute(params![consolidated_at, id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_unembedded_records(
        &self,
        limit: usize,
    ) -> Result<Vec<(String, CandidateKind, ScopeUri, String)>> {
        let mut out = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT e.id, e.scope_uri, e.content_raw
                 FROM memory_events e
                 LEFT JOIN memory_vectors v ON v.record_id = e.id
                 WHERE v.record_id IS NULL
                 ORDER BY e.seq_no ASC
                 LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit as i64], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (id, scope_raw, content) = row?;
                if let Ok(scope) = ScopeUri::parse(&scope_raw) {
                    out.push((id, CandidateKind::RawEvent, scope, content));
                }
            }
        }
        if out.len() < limit {
            let remaining = limit - out.len();
            let mut stmt = self.conn.prepare(
                "SELECT i.id, i.scope_uri, i.content
                 FROM memory_items i
                 LEFT JOIN memory_vectors v ON v.record_id = i.id
                 WHERE i.status IN ('active', 'contested')
                   AND v.record_id IS NULL
                 ORDER BY i.created_at ASC
                 LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![remaining as i64], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (id, scope_raw, content) = row?;
                if let Ok(scope) = ScopeUri::parse(&scope_raw) {
                    out.push((id, CandidateKind::CuratedItem, scope, content));
                }
            }
        }
        Ok(out)
    }

    pub fn get_event(&self, id: &str) -> Result<Option<MemoryEvent>> {
        self.conn
            .query_row(
                "SELECT seq_no, id, session_id, scope_uri, author_id, content_raw,
                        occurred_at, ingested_at, sha256, verification_status,
                        consolidated_at, token_estimate
                 FROM memory_events WHERE id = ?1",
                params![id],
                row_to_event,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn get_item(&self, id: &str) -> Result<Option<MemoryItem>> {
        self.conn
            .query_row(
                "SELECT id, item_type, scope_uri, content, source_event_ids,
                        valid_from, valid_to, status, supersedes_id, confidence,
                        reinforcement_count, last_accessed_at, created_at, verification_status
                 FROM memory_items WHERE id = ?1",
                params![id],
                row_to_item,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn timeline(
        &self,
        scope_uri: &ScopeUri,
        since: Option<&str>,
        until: Option<&str>,
        limit: usize,
    ) -> Result<Vec<MemoryEvent>> {
        let pattern = scope_uri.sql_like_pattern();
        let exact = scope_uri.as_str();
        let mut stmt = self.conn.prepare(
            "SELECT seq_no, id, session_id, scope_uri, author_id, content_raw,
                    occurred_at, ingested_at, sha256, verification_status,
                    consolidated_at, token_estimate
             FROM memory_events
             WHERE (scope_uri = ?1 OR scope_uri LIKE ?2)
               AND (?3 IS NULL OR occurred_at >= ?3)
               AND (?4 IS NULL OR occurred_at <= ?4)
             ORDER BY occurred_at ASC, seq_no ASC
             LIMIT ?5",
        )?;
        let rows = stmt.query_map(
            params![exact, pattern, since, until, limit as i64],
            row_to_event,
        )?;
        let mut events = Vec::new();
        for row in rows {
            events.push(row?);
        }
        Ok(events)
    }

    pub fn upsert_entity(
        &self,
        name: &str,
        entity_type: &str,
        scope_uri: &ScopeUri,
    ) -> Result<Entity> {
        let canonical = name.trim();
        if canonical.is_empty() {
            return Err(ElingError::InvalidInput(
                "entity name cannot be empty".to_string(),
            ));
        }
        if let Some(existing) = self
            .conn
            .query_row(
                "SELECT id, name, entity_type, scope_uri, created_at
                 FROM memory_entities
                 WHERE name = ?1 AND scope_uri = ?2",
                params![canonical, scope_uri.as_str()],
                |row| {
                    let scope_str: String = row.get(3)?;
                    Ok(Entity {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        entity_type: row.get(2)?,
                        scope_uri: ScopeUri::parse(&scope_str)
                            .unwrap_or_else(|_| ScopeUri::default_personal("default")),
                        created_at: row.get(4)?,
                    })
                },
            )
            .optional()?
        {
            return Ok(existing);
        }

        let id = format!("ent_{}", Uuid::new_v4().simple());
        let created_at = now_iso8601();
        self.conn.execute(
            "INSERT INTO memory_entities (id, name, entity_type, scope_uri, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, canonical, entity_type, scope_uri.as_str(), created_at],
        )?;
        Ok(Entity {
            id,
            name: canonical.to_string(),
            entity_type: entity_type.to_string(),
            scope_uri: scope_uri.clone(),
            created_at,
        })
    }

    pub fn add_link(
        &self,
        source_id: &str,
        target_id: &str,
        relation: RelationKind,
        scope_uri: &ScopeUri,
    ) -> Result<MemoryLink> {
        let id = format!("lnk_{}", Uuid::new_v4().simple());
        let created_at = now_iso8601();
        self.conn.execute(
            "INSERT INTO memory_links (id, source_id, target_id, relation, scope_uri, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                source_id,
                target_id,
                relation.as_str(),
                scope_uri.as_str(),
                created_at,
            ],
        )?;
        Ok(MemoryLink {
            id,
            source_id: source_id.to_string(),
            target_id: target_id.to_string(),
            relation,
            scope_uri: scope_uri.clone(),
            created_at,
        })
    }

    pub fn forget_matching(&self, query: &str, scope_uri: &ScopeUri) -> Result<ForgetReport> {
        let needle = query.trim();
        if needle.is_empty() {
            return Ok(ForgetReport::default());
        }

        let exact = scope_uri.as_str();
        let pattern = scope_uri.sql_like_pattern();
        let like_needle = format!("%{}%", needle.to_lowercase());

        let mut matched_event_ids: HashSet<String> = HashSet::new();
        let mut matched_item_ids: HashSet<String> = HashSet::new();

        for (record_id, kind, _) in self.search_fts(needle, scope_uri, 200)? {
            match kind {
                CandidateKind::RawEvent => {
                    matched_event_ids.insert(record_id);
                }
                CandidateKind::CuratedItem => {
                    matched_item_ids.insert(record_id);
                }
            }
        }

        {
            let mut stmt = self.conn.prepare(
                "SELECT id FROM memory_events
                 WHERE (scope_uri = ?1 OR scope_uri LIKE ?2)
                   AND LOWER(content_raw) LIKE ?3",
            )?;
            let rows = stmt.query_map(params![exact, pattern, like_needle], |row| {
                row.get::<_, String>(0)
            })?;
            for row in rows {
                matched_event_ids.insert(row?);
            }
        }

        {
            let mut stmt = self.conn.prepare(
                "SELECT id FROM memory_items
                 WHERE (scope_uri = ?1 OR scope_uri LIKE ?2)
                   AND LOWER(content) LIKE ?3",
            )?;
            let rows = stmt.query_map(params![exact, pattern, like_needle], |row| {
                row.get::<_, String>(0)
            })?;
            for row in rows {
                matched_item_ids.insert(row?);
            }
        }

        let mut lineage_items: Vec<(String, Vec<String>)> = Vec::new();
        if !matched_event_ids.is_empty() {
            let mut stmt = self.conn.prepare(
                "SELECT id, source_event_ids FROM memory_items
                 WHERE scope_uri = ?1 OR scope_uri LIKE ?2",
            )?;
            let rows = stmt.query_map(params![exact, pattern], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (item_id, sources_raw) = row?;
                if matched_item_ids.contains(&item_id) {
                    continue;
                }
                let sources: Vec<String> = serde_json::from_str(&sources_raw).unwrap_or_default();
                if sources.iter().any(|s| matched_event_ids.contains(s)) {
                    let remaining: Vec<String> = sources
                        .into_iter()
                        .filter(|s| !matched_event_ids.contains(s))
                        .collect();
                    lineage_items.push((item_id, remaining));
                }
            }
        }

        let mut report = ForgetReport::default();
        let tx = self.conn.unchecked_transaction()?;

        for (item_id, remaining_sources) in lineage_items {
            if remaining_sources.is_empty() {
                matched_item_ids.insert(item_id);
            } else {
                let json = serde_json::to_string(&remaining_sources)?;
                tx.execute(
                    "UPDATE memory_items SET source_event_ids = ?1 WHERE id = ?2",
                    params![json, item_id],
                )?;
                report.repaired_items += 1;
            }
        }

        for event_id in &matched_event_ids {
            report.deleted_events +=
                tx.execute("DELETE FROM memory_events WHERE id = ?1", params![event_id])?;
            tx.execute(
                "DELETE FROM fts_memories WHERE record_id = ?1",
                params![event_id],
            )?;
            report.deleted_vectors += tx.execute(
                "DELETE FROM memory_vectors WHERE record_id = ?1",
                params![event_id],
            )?;
            report.deleted_links += tx.execute(
                "DELETE FROM memory_links WHERE source_id = ?1 OR target_id = ?1",
                params![event_id],
            )?;
            tx.execute(
                "DELETE FROM conversation_injections WHERE record_id = ?1",
                params![event_id],
            )?;
        }

        for item_id in &matched_item_ids {
            report.deleted_items +=
                tx.execute("DELETE FROM memory_items WHERE id = ?1", params![item_id])?;
            tx.execute(
                "DELETE FROM fts_memories WHERE record_id = ?1",
                params![item_id],
            )?;
            report.deleted_vectors += tx.execute(
                "DELETE FROM memory_vectors WHERE record_id = ?1",
                params![item_id],
            )?;
            report.deleted_links += tx.execute(
                "DELETE FROM memory_links WHERE source_id = ?1 OR target_id = ?1",
                params![item_id],
            )?;
            tx.execute(
                "DELETE FROM conversation_injections WHERE record_id = ?1",
                params![item_id],
            )?;
        }

        tx.commit()?;
        Ok(report)
    }

    pub fn repair_stale_descendants(&self, superseded_event_id: &str) -> Result<usize> {
        let mut stale_ids = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT id, source_event_ids FROM memory_items WHERE status = 'active'",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (item_id, sources_raw) = row?;
                let sources: Vec<String> = serde_json::from_str(&sources_raw).unwrap_or_default();
                if sources.iter().any(|s| s == superseded_event_id) {
                    stale_ids.push(item_id);
                }
            }
        }
        if stale_ids.is_empty() {
            return Ok(0);
        }
        let now = now_iso8601();
        let tx = self.conn.unchecked_transaction()?;
        for id in &stale_ids {
            tx.execute(
                "UPDATE memory_items
                 SET status = ?1, valid_to = COALESCE(valid_to, ?2)
                 WHERE id = ?3",
                params![ItemStatus::Superseded.as_str(), now, id],
            )?;
        }
        tx.commit()?;
        Ok(stale_ids.len())
    }

    pub fn record_injected_ids(
        &self,
        conversation_id: &str,
        record_ids: &[String],
    ) -> Result<()> {
        if conversation_id.is_empty() || record_ids.is_empty() {
            return Ok(());
        }
        let now = now_iso8601();
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO conversation_injections (
                    conversation_id, record_id, injected_at
                 ) VALUES (?1, ?2, ?3)",
            )?;
            for record_id in record_ids {
                stmt.execute(params![conversation_id, record_id, now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_injected_ids(&self, conversation_id: &str) -> Result<HashSet<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT record_id FROM conversation_injections WHERE conversation_id = ?1",
        )?;
        let rows = stmt.query_map(params![conversation_id], |row| row.get::<_, String>(0))?;
        let mut set = HashSet::new();
        for row in rows {
            set.insert(row?);
        }
        Ok(set)
    }

    pub fn get_transcript_cursor(&self, transcript_path: &str) -> Result<u64> {
        let val: Option<i64> = self
            .conn
            .query_row(
                "SELECT byte_offset FROM transcript_cursors WHERE transcript_path = ?1",
                params![transcript_path],
                |row| row.get(0),
            )
            .optional()?;
        Ok(val.unwrap_or(0).max(0) as u64)
    }

    pub fn set_transcript_cursor(&self, transcript_path: &str, byte_offset: u64) -> Result<()> {
        let now = now_iso8601();
        self.conn.execute(
            "INSERT INTO transcript_cursors (transcript_path, byte_offset, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(transcript_path) DO UPDATE SET
                byte_offset = excluded.byte_offset,
                updated_at = excluded.updated_at",
            params![transcript_path, byte_offset as i64, now],
        )?;
        Ok(())
    }

    pub fn try_acquire_lease<F>(
        &self,
        lease_key: &str,
        owner_pid: u32,
        ttl_secs: i64,
        is_pid_alive: F,
    ) -> Result<bool>
    where
        F: Fn(u32) -> bool,
    {
        let now = Utc::now();
        let now_str = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let expires_str =
            (now + Duration::seconds(ttl_secs.max(1))).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);

        let tx = self.conn.unchecked_transaction()?;
        let existing: Option<(i64, String)> = tx
            .query_row(
                "SELECT owner_pid, expires_at FROM sleep_leases WHERE lease_key = ?1",
                params![lease_key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;

        if let Some((existing_pid, existing_expires)) = existing {
            let not_expired = parse_iso8601(&existing_expires)
                .map(|exp| exp > now)
                .unwrap_or(false);
            let alive = existing_pid > 0 && is_pid_alive(existing_pid as u32);
            if not_expired && alive && existing_pid as u32 != owner_pid {
                tx.commit()?;
                return Ok(false);
            }
            tx.execute(
                "UPDATE sleep_leases
                 SET owner_pid = ?1, acquired_at = ?2, expires_at = ?3
                 WHERE lease_key = ?4",
                params![owner_pid as i64, now_str, expires_str, lease_key],
            )?;
            tx.commit()?;
            return Ok(true);
        }

        tx.execute(
            "INSERT INTO sleep_leases (lease_key, owner_pid, acquired_at, expires_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![lease_key, owner_pid as i64, now_str, expires_str],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn release_lease(&self, lease_key: &str, owner_pid: u32) -> Result<()> {
        self.conn.execute(
            "DELETE FROM sleep_leases WHERE lease_key = ?1 AND owner_pid = ?2",
            params![lease_key, owner_pid as i64],
        )?;
        Ok(())
    }

    pub fn touch_items(&self, item_ids: &[String]) -> Result<()> {
        if item_ids.is_empty() {
            return Ok(());
        }
        let now = now_iso8601();
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE memory_items
                 SET reinforcement_count = reinforcement_count + 1,
                     last_accessed_at = ?1
                 WHERE id = ?2",
            )?;
            for id in item_ids {
                stmt.execute(params![now, id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_all_scopes(&self) -> Result<Vec<ScopeUri>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT scope_uri FROM memory_items
             UNION
             SELECT DISTINCT scope_uri FROM memory_events",
        )?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut scopes = Vec::new();
        for row in rows {
            if let Ok(scope) = ScopeUri::parse(&row?) {
                scopes.push(scope);
            }
        }
        Ok(scopes)
    }
}

fn row_to_event(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryEvent> {
    let scope_str: String = row.get(3)?;
    let verification_str: String = row.get(9)?;
    Ok(MemoryEvent {
        seq_no: row.get(0)?,
        id: row.get(1)?,
        session_id: row.get(2)?,
        scope_uri: ScopeUri::parse(&scope_str)
            .unwrap_or_else(|_| ScopeUri::default_personal("default")),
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

fn row_to_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryItem> {
    let item_type_raw: String = row.get(1)?;
    let scope_str: String = row.get(2)?;
    let sources_raw: String = row.get(4)?;
    let status_raw: String = row.get(7)?;
    let verification_raw: String = row.get(13)?;
    let source_event_ids: Vec<String> = serde_json::from_str(&sources_raw).unwrap_or_default();
    Ok(MemoryItem {
        id: row.get(0)?,
        item_type: ItemType::parse(&item_type_raw).unwrap_or(ItemType::EpisodicNote),
        scope_uri: ScopeUri::parse(&scope_str)
            .unwrap_or_else(|_| ScopeUri::default_personal("default")),
        content: row.get(3)?,
        source_event_ids,
        valid_from: row.get(5)?,
        valid_to: row.get(6)?,
        status: ItemStatus::parse(&status_raw).unwrap_or(ItemStatus::Active),
        supersedes_id: row.get(8)?,
        confidence: row.get(9)?,
        reinforcement_count: row.get(10)?,
        last_accessed_at: row.get(11)?,
        created_at: row.get(12)?,
        verification_status: VerificationStatus::parse(&verification_raw),
    })
}

pub fn build_safe_fts_query(raw: &str) -> Option<String> {
    let tokens: Vec<String> = raw
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .map(str::trim)
        .filter(|t| t.len() >= 2)
        .take(16)
        .map(|t| format!("\"{}\"", t.replace('"', "")))
        .collect();
    if tokens.is_empty() {
        return None;
    }
    Some(tokens.join(" OR "))
}

fn encode_f32_le(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 4);
    for &v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn decode_f32_le(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}
