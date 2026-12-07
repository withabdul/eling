use rusqlite::{params, params_from_iter, types::Value as SqlValue};
use std::collections::HashMap;

use crate::core::domain::{normalize_vector, CandidateKind, ScopeUri};
use crate::core::error::Result;
use crate::store::{build_scopes_clause, scope_params, MemoryStore};

use super::update_top2;

struct DocVectorRow {
    record_id: String,
    kind: CandidateKind,
    vector: Vec<f32>,
}

struct ChunkVectorRow {
    record_id: String,
    kind: CandidateKind,
    is_user_chunk: bool,
    vector: Vec<f32>,
}

pub struct ScopedVectorIndex {
    dims: usize,
    doc_entries: Vec<DocVectorRow>,
    chunk_entries: Vec<ChunkVectorRow>,
}

impl ScopedVectorIndex {
    pub fn total_vectors(&self) -> usize {
        self.doc_entries.len() + self.chunk_entries.len()
    }

    pub fn search_docs(
        &self,
        query_vector: &[f32],
        limit: usize,
    ) -> Vec<(String, CandidateKind, f64)> {
        if query_vector.len() != self.dims || self.dims == 0 || limit == 0 {
            return Vec::new();
        }
        let normalized_q = normalize_vector(query_vector, None);
        let mut scored: Vec<(String, CandidateKind, f64)> = Vec::new();
        for entry in &self.doc_entries {
            let sim = dot_product_f32(&normalized_q, &entry.vector);
            if sim > 0.0 {
                scored.push((entry.record_id.clone(), entry.kind, sim));
            }
        }
        scored.sort_by(|a, b| b.2.total_cmp(&a.2));
        scored.truncate(limit);
        scored
    }

    pub fn search_chunks(
        &self,
        query_vector: &[f32],
        limit: usize,
        prefer_user_chunks: bool,
    ) -> Vec<(String, CandidateKind, f64, f64)> {
        if query_vector.len() != self.dims || self.dims == 0 || limit == 0 {
            return Vec::new();
        }
        let normalized_q = normalize_vector(query_vector, None);
        let mut agg: HashMap<(String, CandidateKind), (f64, f64)> = HashMap::new();
        for entry in &self.chunk_entries {
            let mut sim = dot_product_f32(&normalized_q, &entry.vector);
            if sim > 0.0 {
                if prefer_user_chunks && entry.is_user_chunk {
                    sim = (sim * 1.06).min(1.0);
                }
                update_top2(&mut agg, (entry.record_id.clone(), entry.kind), sim);
            }
        }
        rank_chunk_agg(agg, limit)
    }
}

impl MemoryStore {
    pub fn load_scoped_vectors(
        &self,
        scope_uri: &ScopeUri,
        dims: usize,
    ) -> Result<ScopedVectorIndex> {
        self.load_scoped_vectors_multi(std::slice::from_ref(scope_uri), dims)
    }

    pub fn load_scoped_vectors_multi(
        &self,
        scopes: &[ScopeUri],
        dims: usize,
    ) -> Result<ScopedVectorIndex> {
        if dims == 0 || scopes.is_empty() {
            return Ok(ScopedVectorIndex {
                dims: 0,
                doc_entries: Vec::new(),
                chunk_entries: Vec::new(),
            });
        }
        let (scope_clause, mut values) = build_scopes_clause(scopes, 1);
        let dims_idx = values.len() + 1;
        values.push(SqlValue::Integer(dims as i64));
        let expected_bytes = dims * 4;

        let mut doc_entries = Vec::new();
        {
            let sql = format!(
                "SELECT record_id, record_kind, vector
                 FROM memory_vectors
                 WHERE {scope_clause}
                   AND dims = ?{dims_idx}"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(values.iter()), |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                ))
            })?;
            for row in rows {
                let (record_id, kind_raw, blob) = row?;
                if blob.len() != expected_bytes {
                    continue;
                }
                if let Some(kind) = CandidateKind::parse(&kind_raw) {
                    doc_entries.push(DocVectorRow {
                        record_id,
                        kind,
                        vector: decode_f32_le_bytes(&blob),
                    });
                }
            }
        }

        let mut chunk_entries = Vec::new();
        {
            let sql = format!(
                "SELECT record_id, record_kind, is_user_chunk, vector
                 FROM memory_chunk_vectors
                 WHERE {scope_clause}
                   AND dims = ?{dims_idx}"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(values.iter()), |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Vec<u8>>(3)?,
                ))
            })?;
            for row in rows {
                let (record_id, kind_raw, is_user, blob) = row?;
                if blob.len() != expected_bytes {
                    continue;
                }
                if let Some(kind) = CandidateKind::parse(&kind_raw) {
                    chunk_entries.push(ChunkVectorRow {
                        record_id,
                        kind,
                        is_user_chunk: is_user != 0,
                        vector: decode_f32_le_bytes(&blob),
                    });
                }
            }
        }

        Ok(ScopedVectorIndex {
            dims,
            doc_entries,
            chunk_entries,
        })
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

        let mut scored: Vec<(String, CandidateKind, f64)> = Vec::new();
        for row in rows {
            let (record_id, kind_raw, blob) = row?;
            let Some(kind) = CandidateKind::parse(&kind_raw) else {
                continue;
            };
            let sim = dot_product_le_bytes(&normalized_q, &blob);
            if sim > 0.0 {
                scored.push((record_id, kind, sim));
            }
        }
        scored.sort_by(|a, b| b.2.total_cmp(&a.2));
        scored.truncate(limit);
        Ok(scored)
    }

    pub fn search_chunk_vectors(
        &self,
        query_vector: &[f32],
        scope_uri: &ScopeUri,
        limit: usize,
        prefer_user_chunks: bool,
    ) -> Result<Vec<(String, CandidateKind, f64, f64)>> {
        if query_vector.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let normalized_q = normalize_vector(query_vector, None);
        let (exact, pattern) = scope_params(scope_uri);
        let mut stmt = self.conn.prepare(
            "SELECT record_id, record_kind, is_user_chunk, vector
             FROM memory_chunk_vectors
             WHERE (scope_uri = ?1 OR scope_uri LIKE ?2 ESCAPE '\\')
               AND dims = ?3",
        )?;
        let rows = stmt.query_map(params![exact, pattern, normalized_q.len() as i64], |row| {
            let record_id: String = row.get(0)?;
            let kind_raw: String = row.get(1)?;
            let is_user: i64 = row.get(2)?;
            let blob: Vec<u8> = row.get(3)?;
            Ok((record_id, kind_raw, is_user != 0, blob))
        })?;

        let mut agg: HashMap<(String, CandidateKind), (f64, f64)> = HashMap::new();
        for row in rows {
            let (record_id, kind_raw, is_user, blob) = row?;
            let Some(kind) = CandidateKind::parse(&kind_raw) else {
                continue;
            };
            let mut sim = dot_product_le_bytes(&normalized_q, &blob);
            if sim > 0.0 {
                if prefer_user_chunks && is_user {
                    sim = (sim * 1.06).min(1.0);
                }
                update_top2(&mut agg, (record_id, kind), sim);
            }
        }
        Ok(rank_chunk_agg(agg, limit))
    }
}

fn rank_chunk_agg(
    agg: HashMap<(String, CandidateKind), (f64, f64)>,
    limit: usize,
) -> Vec<(String, CandidateKind, f64, f64)> {
    let mut ranked: Vec<(String, CandidateKind, f64, f64)> = agg
        .into_iter()
        .map(|((id, kind), (b1, b2))| {
            let top2_mean = if b2 > 0.0 { 0.5 * (b1 + b2) } else { b1 };
            (id, kind, b1, top2_mean)
        })
        .collect();
    ranked.sort_by(|a, b| {
        let sa = 0.80 * a.2 + 0.20 * a.3;
        let sb = 0.80 * b.2 + 0.20 * b.3;
        sb.total_cmp(&sa)
    });
    ranked.truncate(limit);
    ranked
}

pub(super) fn encode_f32_le(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 4);
    for &v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

pub(super) fn dot_product_f32(a: &[f32], b: &[f32]) -> f64 {
    if a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0_f64;
    for (&x, &y) in a.iter().zip(b.iter()) {
        dot += f64::from(x) * f64::from(y);
    }
    dot
}

pub(super) fn dot_product_le_bytes(normalized_query: &[f32], blob: &[u8]) -> f64 {
    if normalized_query.len() * 4 != blob.len() {
        return 0.0;
    }
    let mut dot = 0.0_f64;
    for (&q, chunk) in normalized_query.iter().zip(blob.chunks_exact(4)) {
        let v = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        dot += f64::from(q) * f64::from(v);
    }
    dot
}

pub(crate) fn decode_f32_le_bytes(blob: &[u8]) -> Vec<f32> {
    blob.chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}
