use rusqlite::params;

use crate::core::domain::{
    cosine_similarity, normalize_vector, now_iso8601, CandidateKind, ScopeUri,
};
use crate::core::error::{ElingError, Result};
use crate::store::{scope_params, MemoryStore};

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

    pub fn search_fts(
        &self,
        query: &str,
        scope_uri: &ScopeUri,
        limit: usize,
    ) -> Result<Vec<(String, CandidateKind, f64)>> {
        let Some(fts_expr) = build_safe_fts_query(query) else {
            return Ok(Vec::new());
        };
        let (exact, pattern) = scope_params(scope_uri);
        let mut stmt = self.conn.prepare(
            "SELECT record_id, record_kind, bm25(fts_memories) AS rank_score
             FROM fts_memories
             WHERE fts_memories MATCH ?1
               AND (scope_uri = ?2 OR scope_uri LIKE ?3 ESCAPE '\\')
             ORDER BY rank_score ASC
             LIMIT ?4",
        )?;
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
        let (exact, pattern) = scope_params(scope_uri);
        let mut stmt = self.conn.prepare(
            "SELECT record_id, record_kind, vector
             FROM memory_vectors
             WHERE (scope_uri = ?1 OR scope_uri LIKE ?2 ESCAPE '\\')
               AND dims = ?3",
        )?;
        let rows = stmt.query_map(params![exact, pattern, normalized_q.len() as i64], |row| {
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
