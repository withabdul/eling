use rusqlite::params;
use std::collections::{HashMap, HashSet};

use crate::core::domain::{normalize_vector, now_iso8601, CandidateKind, MemoryEvent, ScopeUri};
use crate::core::error::{ElingError, Result};
use crate::store::{row_to_event, scope_params, MemoryStore};

const RETRIEVAL_STOPWORDS: &[&str] = &[
    "a",
    "about",
    "actually",
    "ago",
    "all",
    "also",
    "am",
    "an",
    "and",
    "any",
    "anyone",
    "anything",
    "are",
    "as",
    "ask",
    "asked",
    "at",
    "be",
    "been",
    "being",
    "both",
    "but",
    "by",
    "can",
    "concerning",
    "could",
    "currently",
    "did",
    "do",
    "does",
    "doing",
    "done",
    "during",
    "each",
    "ever",
    "few",
    "for",
    "from",
    "get",
    "got",
    "had",
    "has",
    "have",
    "having",
    "he",
    "her",
    "here",
    "hers",
    "him",
    "his",
    "how",
    "i",
    "if",
    "in",
    "into",
    "is",
    "it",
    "its",
    "just",
    "know",
    "lately",
    "many",
    "me",
    "mention",
    "mentioned",
    "might",
    "more",
    "most",
    "much",
    "must",
    "my",
    "no",
    "not",
    "of",
    "off",
    "on",
    "once",
    "or",
    "other",
    "our",
    "ours",
    "out",
    "over",
    "own",
    "please",
    "really",
    "recall",
    "recently",
    "recommend",
    "recommendations",
    "regarding",
    "remember",
    "said",
    "same",
    "say",
    "saying",
    "she",
    "should",
    "so",
    "some",
    "someone",
    "something",
    "such",
    "suggest",
    "suggestions",
    "talk",
    "talked",
    "talking",
    "tell",
    "than",
    "that",
    "the",
    "their",
    "theirs",
    "them",
    "then",
    "there",
    "these",
    "they",
    "thing",
    "things",
    "think",
    "thinking",
    "this",
    "those",
    "thought",
    "through",
    "to",
    "told",
    "too",
    "under",
    "up",
    "us",
    "very",
    "was",
    "we",
    "were",
    "what",
    "when",
    "where",
    "whether",
    "which",
    "while",
    "who",
    "whom",
    "whose",
    "why",
    "will",
    "with",
    "would",
    "you",
    "your",
    "yours",
    "adalah",
    "akan",
    "aku",
    "apa",
    "apakah",
    "atau",
    "bagaimana",
    "belum",
    "bisa",
    "dan",
    "dari",
    "dengan",
    "di",
    "dimana",
    "ini",
    "itu",
    "kamu",
    "kapan",
    "ke",
    "kita",
    "pada",
    "saya",
    "siapa",
    "sudah",
    "tidak",
    "untuk",
    "yang",
];

pub struct ChunkVectorEntry<'a> {
    pub record_id: &'a str,
    pub chunk_index: usize,
    pub record_kind: CandidateKind,
    pub scope_uri: &'a ScopeUri,
    pub model_name: &'a str,
    pub vector: &'a [f32],
    pub is_user_chunk: bool,
}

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

    pub fn search_fts(
        &self,
        query: &str,
        scope_uri: &ScopeUri,
        limit: usize,
    ) -> Result<Vec<(String, CandidateKind, f64)>> {
        let Some(fts_expr) = build_safe_fts_query(query) else {
            return Ok(Vec::new());
        };
        self.run_fts_doc_query(&fts_expr, scope_uri, limit)
    }

    pub fn search_fts_chunks(
        &self,
        query: &str,
        scope_uri: &ScopeUri,
        limit: usize,
        prefer_user_chunks: bool,
    ) -> Result<Vec<(String, CandidateKind, f64, f64)>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let Some(fts_expr) = build_safe_fts_query(query) else {
            return Ok(Vec::new());
        };
        let (exact, pattern) = scope_params(scope_uri);
        let raw_limit = (limit * 6).max(60);
        let mut stmt = self.conn.prepare(
            "SELECT record_id, record_kind, is_user_chunk, bm25(fts_chunks) AS rank_score
             FROM fts_chunks
             WHERE fts_chunks MATCH ?1
               AND (scope_uri = ?2 OR scope_uri LIKE ?3 ESCAPE '\\')
             ORDER BY rank_score ASC
             LIMIT ?4",
        )?;
        let rows = stmt.query_map(params![fts_expr, exact, pattern, raw_limit as i64], |row| {
            let record_id: String = row.get(0)?;
            let kind_raw: String = row.get(1)?;
            let is_user: i64 = row.get(2)?;
            let bm25_val: f64 = row.get(3)?;
            Ok((record_id, kind_raw, is_user != 0, bm25_val))
        })?;

        let mut agg: HashMap<(String, CandidateKind), (f64, f64)> = HashMap::new();
        for row in rows {
            let (record_id, kind_raw, is_user, bm25_val) = row?;
            let Some(kind) = CandidateKind::parse(&kind_raw) else {
                continue;
            };
            let mut score = (-bm25_val).max(0.0);
            if prefer_user_chunks && is_user {
                score *= 1.16;
            }
            update_top2(&mut agg, (record_id, kind), score);
        }

        let mut ranked: Vec<(String, CandidateKind, f64, f64)> = agg
            .into_iter()
            .map(|((id, kind), (b1, b2))| {
                let top2_mean = if b2 > 0.0 { 0.5 * (b1 + b2) } else { b1 };
                (id, kind, b1, top2_mean)
            })
            .collect();
        ranked.sort_by(|a, b| {
            let sa = 0.78 * a.2 + 0.22 * a.3;
            let sb = 0.78 * b.2 + 0.22 * b.3;
            sb.total_cmp(&sa)
        });
        ranked.truncate(limit);
        Ok(ranked)
    }

    pub fn search_fts_phrases(
        &self,
        query: &str,
        scope_uri: &ScopeUri,
        limit: usize,
    ) -> Result<Vec<(String, CandidateKind, f64)>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let Some(phrase_expr) = build_phrase_fts_query(query) else {
            return Ok(Vec::new());
        };
        let (exact, pattern) = scope_params(scope_uri);
        let raw_limit = (limit * 4).max(40);
        let mut best: HashMap<(String, CandidateKind), f64> = HashMap::new();

        {
            let mut stmt = self.conn.prepare(
                "SELECT record_id, record_kind, bm25(fts_chunks) AS rank_score
                 FROM fts_chunks
                 WHERE fts_chunks MATCH ?1
                   AND (scope_uri = ?2 OR scope_uri LIKE ?3 ESCAPE '\\')
                 ORDER BY rank_score ASC
                 LIMIT ?4",
            )?;
            let rows = stmt.query_map(
                params![phrase_expr, exact, pattern, raw_limit as i64],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, f64>(2)?,
                    ))
                },
            )?;
            for row in rows {
                let (record_id, kind_raw, bm25_val) = row?;
                if let Some(kind) = CandidateKind::parse(&kind_raw) {
                    let score = (-bm25_val).max(0.0);
                    let entry = best.entry((record_id, kind)).or_insert(0.0);
                    if score > *entry {
                        *entry = score;
                    }
                }
            }
        }

        for (record_id, kind, score) in self.run_fts_doc_query(&phrase_expr, scope_uri, limit)? {
            let entry = best.entry((record_id, kind)).or_insert(0.0);
            if score > *entry {
                *entry = score;
            }
        }

        let mut ranked: Vec<(String, CandidateKind, f64)> = best
            .into_iter()
            .map(|((id, kind), score)| (id, kind, score))
            .collect();
        ranked.sort_by(|a, b| b.2.total_cmp(&a.2));
        ranked.truncate(limit);
        Ok(ranked)
    }

    fn run_fts_doc_query(
        &self,
        fts_expr: &str,
        scope_uri: &ScopeUri,
        limit: usize,
    ) -> Result<Vec<(String, CandidateKind, f64)>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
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
                results.push((record_id, kind, (-bm25_val).max(0.0)));
            }
        }
        Ok(results)
    }

    pub fn load_scoped_vectors(
        &self,
        scope_uri: &ScopeUri,
        dims: usize,
    ) -> Result<ScopedVectorIndex> {
        if dims == 0 {
            return Ok(ScopedVectorIndex {
                dims: 0,
                doc_entries: Vec::new(),
                chunk_entries: Vec::new(),
            });
        }
        let (exact, pattern) = scope_params(scope_uri);
        let dims_i64 = dims as i64;
        let expected_bytes = dims * 4;

        let mut doc_entries = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT record_id, record_kind, vector
                 FROM memory_vectors
                 WHERE (scope_uri = ?1 OR scope_uri LIKE ?2 ESCAPE '\\')
                   AND dims = ?3",
            )?;
            let rows = stmt.query_map(params![exact, pattern, dims_i64], |row| {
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
            let mut stmt = self.conn.prepare(
                "SELECT record_id, record_kind, is_user_chunk, vector
                 FROM memory_chunk_vectors
                 WHERE (scope_uri = ?1 OR scope_uri LIKE ?2 ESCAPE '\\')
                   AND dims = ?3",
            )?;
            let rows = stmt.query_map(params![exact, pattern, dims_i64], |row| {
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
        Ok(ranked)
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

    pub fn search_by_entities(
        &self,
        query: &str,
        scope_uri: &ScopeUri,
        limit: usize,
    ) -> Result<Vec<(String, CandidateKind, f64)>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let query_tokens: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-' && c != '/')
            .map(str::to_lowercase)
            .filter(|t| t.len() >= 3 && !is_retrieval_stopword(t))
            .collect();
        if query_tokens.is_empty() {
            return Ok(Vec::new());
        }

        let (exact, pattern) = scope_params(scope_uri);
        let mut matched_entities: Vec<String> = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT id, name FROM memory_entities
                 WHERE scope_uri = ?1 OR scope_uri LIKE ?2 ESCAPE '\\'",
            )?;
            let rows = stmt.query_map(params![exact, pattern], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (ent_id, name) = row?;
                let lower = name.to_lowercase();
                let hit = query_tokens.iter().any(|tok| {
                    lower == *tok
                        || (tok.len() >= 4 && (lower.contains(tok) || tok.contains(&lower)))
                });
                if hit {
                    matched_entities.push(ent_id);
                }
            }
        }
        if matched_entities.is_empty() {
            return Ok(Vec::new());
        }

        let mut item_scores: HashMap<String, f64> = HashMap::new();
        let mut one_hop_items: Vec<String> = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT source_id FROM memory_links
                 WHERE target_id = ?1
                   AND relation = 'mentions'
                   AND (scope_uri = ?2 OR scope_uri LIKE ?3 ESCAPE '\\')",
            )?;
            for ent_id in &matched_entities {
                let rows = stmt.query_map(params![ent_id, exact, pattern], |row| {
                    row.get::<_, String>(0)
                })?;
                for row in rows {
                    let item_id = row?;
                    if !item_scores.contains_key(&item_id) {
                        one_hop_items.push(item_id.clone());
                    }
                    *item_scores.entry(item_id).or_insert(0.0) += 1.0;
                }
            }
        }

        let matched_set: HashSet<String> = matched_entities.into_iter().collect();
        let mut bridge_entities: HashSet<String> = HashSet::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT target_id FROM memory_links
                 WHERE source_id = ?1 AND relation = 'mentions'",
            )?;
            for item_id in one_hop_items.iter().take(12) {
                let rows = stmt.query_map(params![item_id], |row| row.get::<_, String>(0))?;
                for row in rows {
                    let target = row?;
                    if !matched_set.contains(&target) {
                        bridge_entities.insert(target);
                    }
                }
            }
        }

        if !bridge_entities.is_empty() {
            let mut stmt = self.conn.prepare(
                "SELECT source_id FROM memory_links
                 WHERE target_id = ?1
                   AND relation = 'mentions'
                   AND (scope_uri = ?2 OR scope_uri LIKE ?3 ESCAPE '\\')",
            )?;
            for ent_id in bridge_entities.into_iter().take(16) {
                let rows = stmt.query_map(params![ent_id, exact, pattern], |row| {
                    row.get::<_, String>(0)
                })?;
                for row in rows {
                    let item_id = row?;
                    *item_scores.entry(item_id).or_insert(0.0) += 0.45;
                }
            }
        }

        let mut ranked: Vec<(String, CandidateKind, f64)> = item_scores
            .into_iter()
            .map(|(id, score)| (id, CandidateKind::CuratedItem, score))
            .collect();
        ranked.sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        ranked.truncate(limit);
        Ok(ranked)
    }

    pub fn grep_literal(
        &self,
        pattern: &str,
        scope_uri: &ScopeUri,
        case_sensitive: bool,
        limit: usize,
    ) -> Result<Vec<MemoryEvent>> {
        let trimmed = pattern.trim();
        if trimmed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let (exact, scope_like) = scope_params(scope_uri);
        let mut stmt = self.conn.prepare(
            "SELECT seq_no, id, session_id, scope_uri, author_id, content_raw,
                    occurred_at, ingested_at, sha256, verification_status,
                    consolidated_at, token_estimate
             FROM memory_events
             WHERE scope_uri = ?1 OR scope_uri LIKE ?2 ESCAPE '\\'
             ORDER BY occurred_at DESC, seq_no DESC",
        )?;
        let rows = stmt.query_map(params![exact, scope_like], row_to_event)?;
        let mut matched = Vec::new();
        for row in rows {
            let evt = row?;
            if matches_literal_or_glob(&evt.content_raw, trimmed, case_sensitive) {
                matched.push(evt);
                if matched.len() >= limit {
                    break;
                }
            }
        }
        matched.reverse();
        Ok(matched)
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

pub fn is_retrieval_stopword(token: &str) -> bool {
    RETRIEVAL_STOPWORDS.contains(&token)
}

pub fn build_safe_fts_query(raw: &str) -> Option<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut filtered: Vec<String> = Vec::new();
    let mut fallback: Vec<String> = Vec::new();

    for raw_tok in raw.split(|c: char| !c.is_alphanumeric() && c != '_') {
        let trimmed = raw_tok.trim();
        if trimmed.len() < 2 {
            continue;
        }
        let lower = trimmed.to_lowercase();
        let escaped = format!("\"{}\"", trimmed.replace('"', ""));
        if fallback.len() < 16 && !fallback.contains(&escaped) {
            fallback.push(escaped.clone());
        }
        if is_retrieval_stopword(&lower) {
            continue;
        }
        if seen.insert(lower) {
            filtered.push(escaped);
            if filtered.len() >= 32 {
                break;
            }
        }
    }

    let chosen = if filtered.is_empty() {
        fallback
    } else {
        filtered
    };
    if chosen.is_empty() {
        None
    } else {
        Some(chosen.join(" OR "))
    }
}

pub fn build_phrase_fts_query(raw: &str) -> Option<String> {
    let mut phrases: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for quoted in extract_quoted_spans(raw) {
        let words: Vec<String> = quoted
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .map(|w| w.trim().to_lowercase())
            .filter(|w| w.len() >= 2)
            .collect();
        if words.len() >= 2 && words.len() <= 6 {
            let key = words.join(" ");
            if seen.insert(key.clone()) {
                phrases.push(format!("\"{}\"", key.replace('"', "")));
                if phrases.len() >= 14 {
                    return Some(phrases.join(" OR "));
                }
            }
        }
    }

    for segment in raw.split([',', '.', '?', '!', ';', ':', '(', ')']) {
        let mut prev_content: Option<String> = None;
        for tok in segment.split(|c: char| !c.is_alphanumeric() && c != '_') {
            let trimmed = tok.trim();
            if trimmed.len() < 2 {
                prev_content = None;
                continue;
            }
            let lower = trimmed.to_lowercase();
            if is_retrieval_stopword(&lower) {
                prev_content = None;
                continue;
            }
            if let Some(prev) = prev_content.take() {
                if prev != lower {
                    let key = format!("{prev} {lower}");
                    if seen.insert(key) {
                        phrases.push(format!(
                            "\"{} {}\"",
                            prev.replace('"', ""),
                            lower.replace('"', "")
                        ));
                        if phrases.len() >= 14 {
                            return Some(phrases.join(" OR "));
                        }
                    }
                }
            }
            prev_content = Some(lower);
        }
    }

    if phrases.is_empty() {
        None
    } else {
        Some(phrases.join(" OR "))
    }
}

pub fn extract_quoted_spans(raw: &str) -> Vec<String> {
    let mut spans = Vec::new();
    for quote_char in ['"', '\''] {
        let chars: Vec<(usize, char)> = raw.char_indices().collect();
        let mut i = 0;
        while i < chars.len() {
            if chars[i].1 == quote_char {
                let prev_is_alnum = i > 0 && chars[i - 1].1.is_alphanumeric();
                if !prev_is_alnum {
                    let start_byte = chars[i].0 + quote_char.len_utf8();
                    let mut j = i + 1;
                    while j < chars.len() {
                        let next_is_alnum = j + 1 < chars.len() && chars[j + 1].1.is_alphanumeric();
                        if chars[j].1 == quote_char && !next_is_alnum {
                            let inner = raw[start_byte..chars[j].0].trim();
                            if inner.len() >= 3 && inner.len() <= 80 {
                                spans.push(inner.to_string());
                            }
                            i = j;
                            break;
                        }
                        j += 1;
                    }
                }
            }
            i += 1;
        }
    }
    spans
}

fn update_top2(
    map: &mut HashMap<(String, CandidateKind), (f64, f64)>,
    key: (String, CandidateKind),
    score: f64,
) {
    let entry = map.entry(key).or_insert((0.0, 0.0));
    if score > entry.0 {
        entry.1 = entry.0;
        entry.0 = score;
    } else if score > entry.1 {
        entry.1 = score;
    }
}

fn encode_f32_le(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 4);
    for &v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn dot_product_f32(a: &[f32], b: &[f32]) -> f64 {
    if a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0_f64;
    for (&x, &y) in a.iter().zip(b.iter()) {
        dot += f64::from(x) * f64::from(y);
    }
    dot
}

fn dot_product_le_bytes(normalized_query: &[f32], blob: &[u8]) -> f64 {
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

fn decode_f32_le_bytes(blob: &[u8]) -> Vec<f32> {
    blob.chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

pub fn matches_literal_or_glob(haystack: &str, pattern: &str, case_sensitive: bool) -> bool {
    let (h, p) = if case_sensitive {
        (haystack.to_string(), pattern.to_string())
    } else {
        (haystack.to_lowercase(), pattern.to_lowercase())
    };
    if !p.contains('*') {
        return h.contains(&p);
    }
    let parts: Vec<&str> = p.split('*').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return true;
    }
    let mut cursor = 0;
    for part in parts {
        let Some(pos) = h[cursor..].find(part) else {
            return false;
        };
        cursor += pos + part.len();
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_safe_fts_query_filters_stopwords_and_preserves_late_keywords() {
        let q = build_safe_fts_query(
            "What did I mention I was thinking about doing on the weekend after I finished reading that book by Haruki Murakami?",
        )
        .expect("query generated");
        assert!(q.contains("\"Haruki\""));
        assert!(q.contains("\"Murakami\""));
        assert!(q.contains("\"weekend\""));
        assert!(!q.contains("\"the\""));
        assert!(!q.contains("\"about\""));
        assert!(!q.contains("\"What\""));
    }

    #[test]
    fn build_phrase_fts_query_extracts_adjacent_content_bigrams() {
        let q = build_phrase_fts_query(
            "Which book by Haruki Murakami did I read at the coffee shop in May?",
        )
        .expect("phrases generated");
        assert!(q.contains("\"haruki murakami\""));
        assert!(q.contains("\"coffee shop\""));
    }
}
