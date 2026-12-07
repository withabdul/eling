use rusqlite::params;
use std::collections::HashMap;

use crate::core::domain::{CandidateKind, MemoryEvent, ScopeUri};
use crate::core::error::Result;
use crate::store::{row_to_event, scope_params, MemoryStore};

use super::query::{build_phrase_fts_query, build_safe_fts_query, matches_literal_or_glob};
use super::update_top2;

impl MemoryStore {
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
}
