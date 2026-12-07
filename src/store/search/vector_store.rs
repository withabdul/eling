use rusqlite::params;

use crate::core::domain::{normalize_vector, now_iso8601, CandidateKind, ScopeUri};
use crate::core::error::{ElingError, Result};
use crate::store::MemoryStore;

use super::vector_index::{decode_f32_le_bytes, dot_product_le_bytes, encode_f32_le};

pub struct ChunkVectorEntry<'a> {
    pub record_id: &'a str,
    pub chunk_index: usize,
    pub record_kind: CandidateKind,
    pub scope_uri: &'a ScopeUri,
    pub model_name: &'a str,
    pub vector: &'a [f32],
    pub is_user_chunk: bool,
}

impl MemoryStore {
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

    pub fn upsert_chunk_vector(&self, entry: &ChunkVectorEntry<'_>) -> Result<()> {
        if entry.vector.is_empty() {
            return Err(ElingError::Embedding("empty vector".to_string()));
        }
        let normalized = normalize_vector(entry.vector, None);
        let bytes = encode_f32_le(&normalized);
        let updated_at = now_iso8601();
        self.conn.execute(
            "INSERT INTO memory_chunk_vectors (
                record_id, chunk_index, record_kind, scope_uri,
                model_name, dims, vector, is_user_chunk, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(record_id, chunk_index) DO UPDATE SET
                record_kind = excluded.record_kind,
                scope_uri = excluded.scope_uri,
                model_name = excluded.model_name,
                dims = excluded.dims,
                vector = excluded.vector,
                is_user_chunk = excluded.is_user_chunk,
                updated_at = excluded.updated_at",
            params![
                entry.record_id,
                entry.chunk_index as i64,
                entry.record_kind.as_str(),
                entry.scope_uri.as_str(),
                entry.model_name,
                normalized.len() as i64,
                bytes,
                i64::from(entry.is_user_chunk),
                updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn upsert_chunk_vectors_batch(&self, entries: &[ChunkVectorEntry<'_>]) -> Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let updated_at = now_iso8601();
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO memory_chunk_vectors (
                    record_id, chunk_index, record_kind, scope_uri,
                    model_name, dims, vector, is_user_chunk, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(record_id, chunk_index) DO UPDATE SET
                    record_kind = excluded.record_kind,
                    scope_uri = excluded.scope_uri,
                    model_name = excluded.model_name,
                    dims = excluded.dims,
                    vector = excluded.vector,
                    is_user_chunk = excluded.is_user_chunk,
                    updated_at = excluded.updated_at",
            )?;
            for entry in entries {
                if entry.vector.is_empty() {
                    continue;
                }
                let normalized = normalize_vector(entry.vector, None);
                let bytes = encode_f32_le(&normalized);
                stmt.execute(params![
                    entry.record_id,
                    entry.chunk_index as i64,
                    entry.record_kind.as_str(),
                    entry.scope_uri.as_str(),
                    entry.model_name,
                    normalized.len() as i64,
                    bytes,
                    i64::from(entry.is_user_chunk),
                    updated_at,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn best_vector_for_record(
        &self,
        record_id: &str,
        query_vector: &[f32],
    ) -> Result<Option<Vec<f32>>> {
        if query_vector.is_empty() {
            return Ok(None);
        }
        let normalized_q = normalize_vector(query_vector, None);
        let dims = normalized_q.len() as i64;
        let mut best_sim = f64::NEG_INFINITY;
        let mut best_vec: Option<Vec<f32>> = None;

        {
            let mut stmt = self.conn.prepare(
                "SELECT vector FROM memory_chunk_vectors
                 WHERE record_id = ?1 AND dims = ?2",
            )?;
            let rows = stmt.query_map(params![record_id, dims], |row| row.get::<_, Vec<u8>>(0))?;
            for row in rows {
                let blob = row?;
                let sim = dot_product_le_bytes(&normalized_q, &blob);
                if sim > best_sim {
                    best_sim = sim;
                    best_vec = Some(decode_f32_le_bytes(&blob));
                }
            }
        }

        if best_vec.is_some() {
            return Ok(best_vec);
        }

        let mut stmt = self.conn.prepare(
            "SELECT vector FROM memory_vectors
             WHERE record_id = ?1 AND dims = ?2",
        )?;
        let mut rows = stmt.query_map(params![record_id, dims], |row| row.get::<_, Vec<u8>>(0))?;
        if let Some(row) = rows.next() {
            let blob = row?;
            return Ok(Some(decode_f32_le_bytes(&blob)));
        }
        Ok(None)
    }

    pub fn user_digest_vector_for_record(
        &self,
        record_id: &str,
        dims: usize,
    ) -> Result<Option<Vec<f32>>> {
        if dims == 0 {
            return Ok(None);
        }
        let mut stmt = self.conn.prepare(
            "SELECT vector FROM memory_chunk_vectors
             WHERE record_id = ?1 AND dims = ?2 AND is_user_chunk = 1
             ORDER BY chunk_index ASC
             LIMIT 1",
        )?;
        let mut rows = stmt.query_map(params![record_id, dims as i64], |row| {
            row.get::<_, Vec<u8>>(0)
        })?;
        if let Some(row) = rows.next() {
            let blob = row?;
            return Ok(Some(decode_f32_le_bytes(&blob)));
        }
        Ok(None)
    }

    pub fn clear_all_vectors(&self) -> Result<usize> {
        let tx = self.conn.unchecked_transaction()?;
        let doc_rows = tx.execute("DELETE FROM memory_vectors", [])?;
        let chunk_rows = tx.execute("DELETE FROM memory_chunk_vectors", [])?;
        tx.commit()?;
        Ok(doc_rows + chunk_rows)
    }

    pub fn list_unembedded_records(
        &self,
        limit: usize,
    ) -> Result<Vec<(String, CandidateKind, ScopeUri, String)>> {
        let mut out = Vec::new();
        self.collect_unembedded_rows(
            "SELECT e.id, e.scope_uri, e.content_raw
             FROM memory_events e
             LEFT JOIN memory_vectors v ON v.record_id = e.id
             WHERE v.record_id IS NULL
             ORDER BY e.seq_no ASC
             LIMIT ?1",
            CandidateKind::RawEvent,
            limit,
            &mut out,
        )?;
        if out.len() < limit {
            let remaining = limit - out.len();
            self.collect_unembedded_rows(
                "SELECT i.id, i.scope_uri, i.content
                 FROM memory_items i
                 LEFT JOIN memory_vectors v ON v.record_id = i.id
                 WHERE i.status IN ('active', 'contested')
                   AND v.record_id IS NULL
                 ORDER BY i.created_at ASC
                 LIMIT ?1",
                CandidateKind::CuratedItem,
                remaining,
                &mut out,
            )?;
        }
        Ok(out)
    }

    fn collect_unembedded_rows(
        &self,
        sql: &str,
        kind: CandidateKind,
        limit: usize,
        out: &mut Vec<(String, CandidateKind, ScopeUri, String)>,
    ) -> Result<()> {
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (id, scope_raw, content) = row?;
            match ScopeUri::parse(&scope_raw) {
                Ok(scope) => out.push((id, kind, scope, content)),
                Err(err) => {
                    eprintln!("eling warning: skipping record {id} with invalid scope '{scope_raw}': {err}");
                }
            }
        }
        Ok(())
    }
}
