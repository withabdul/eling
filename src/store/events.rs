use rusqlite::{params, OptionalExtension};
use uuid::Uuid;

use crate::core::chunking::{chunk_event_content, format_fts_date_tokens};
use crate::core::domain::{
    estimate_tokens, now_iso8601, sha256_hex, CandidateKind, MemoryEvent, NewEvent, ScopeUri,
};
use crate::core::error::{ElingError, Result};
use crate::store::{row_to_event, scope_params, MemoryStore};

impl MemoryStore {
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

        let date_tokens = format_fts_date_tokens(&occurred_at);
        let fts_content = if date_tokens.is_empty() {
            input.content_raw.clone()
        } else {
            format!("{}\n{}", input.content_raw, date_tokens)
        };
        tx.execute(
            "INSERT INTO fts_memories (record_id, record_kind, scope_uri, content)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                id,
                CandidateKind::RawEvent.as_str(),
                input.scope_uri.as_str(),
                fts_content,
            ],
        )?;

        let is_user_author = input.author_id.eq_ignore_ascii_case("user");
        let chunks = chunk_event_content(&input.content_raw, Some(&occurred_at));
        if !chunks.is_empty() {
            let mut chunk_stmt = tx.prepare(
                "INSERT INTO fts_chunks (
                    record_id, chunk_index, record_kind, scope_uri, is_user_chunk, content
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for chunk in &chunks {
                let is_user_chunk = chunk.is_user_digest || is_user_author;
                chunk_stmt.execute(params![
                    id,
                    chunk.chunk_index as i64,
                    CandidateKind::RawEvent.as_str(),
                    input.scope_uri.as_str(),
                    i64::from(is_user_chunk),
                    chunk.fts_text,
                ])?;
            }
        }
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
            let mut stmt =
                tx.prepare("UPDATE memory_events SET consolidated_at = ?1 WHERE id = ?2")?;
            for id in event_ids {
                stmt.execute(params![consolidated_at, id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn timeline(
        &self,
        scope_uri: &ScopeUri,
        since: Option<&str>,
        until: Option<&str>,
        limit: usize,
    ) -> Result<Vec<MemoryEvent>> {
        let (exact, pattern) = scope_params(scope_uri);
        let mut stmt = self.conn.prepare(
            "SELECT seq_no, id, session_id, scope_uri, author_id, content_raw,
                    occurred_at, ingested_at, sha256, verification_status,
                    consolidated_at, token_estimate
             FROM memory_events
             WHERE (scope_uri = ?1 OR scope_uri LIKE ?2 ESCAPE '\\')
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

    pub fn recent_events(&self, scope_uri: &ScopeUri, limit: usize) -> Result<Vec<MemoryEvent>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let (exact, pattern) = scope_params(scope_uri);
        let mut stmt = self.conn.prepare(
            "SELECT seq_no, id, session_id, scope_uri, author_id, content_raw,
                    occurred_at, ingested_at, sha256, verification_status,
                    consolidated_at, token_estimate
             FROM memory_events
             WHERE scope_uri = ?1 OR scope_uri LIKE ?2 ESCAPE '\\'
             ORDER BY occurred_at DESC, seq_no DESC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![exact, pattern, limit as i64], row_to_event)?;
        let mut events = Vec::new();
        for row in rows {
            events.push(row?);
        }
        events.reverse();
        Ok(events)
    }

    pub fn list_events_by_author(&self, author_id: &str, limit: usize) -> Result<Vec<MemoryEvent>> {
        let mut stmt = self.conn.prepare(
            "SELECT seq_no, id, session_id, scope_uri, author_id, content_raw,
                    occurred_at, ingested_at, sha256, verification_status,
                    consolidated_at, token_estimate
             FROM memory_events
             WHERE author_id = ?1
             ORDER BY seq_no ASC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![author_id, limit as i64], row_to_event)?;
        let mut events = Vec::new();
        for row in rows {
            events.push(row?);
        }
        Ok(events)
    }

    pub fn prune_events_by_ids(&self, event_ids: &[String]) -> Result<usize> {
        if event_ids.is_empty() {
            return Ok(0);
        }
        let mut deleted = 0;
        let tx = self.conn.unchecked_transaction()?;
        for id in event_ids {
            deleted += tx.execute("DELETE FROM memory_events WHERE id = ?1", params![id])?;
            tx.execute("DELETE FROM fts_memories WHERE record_id = ?1", params![id])?;
            tx.execute("DELETE FROM fts_chunks WHERE record_id = ?1", params![id])?;
            tx.execute(
                "DELETE FROM memory_vectors WHERE record_id = ?1",
                params![id],
            )?;
            tx.execute(
                "DELETE FROM memory_chunk_vectors WHERE record_id = ?1",
                params![id],
            )?;
            tx.execute(
                "DELETE FROM memory_links WHERE source_id = ?1 OR target_id = ?1",
                params![id],
            )?;
            tx.execute(
                "DELETE FROM conversation_injections WHERE record_id = ?1",
                params![id],
            )?;
        }
        tx.commit()?;
        Ok(deleted)
    }
}
