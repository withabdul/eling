use rusqlite::{params_from_iter, types::Value as SqlValue};
use std::collections::HashMap;

use crate::core::domain::{CandidateKind, MemoryEvent, ScopeUri};
use crate::core::error::Result;
use crate::store::{build_scopes_clause, row_to_event, MemoryStore, EVENT_SELECT_COLS};

use super::query::{build_phrase_fts_query, build_safe_fts_query, matches_literal_or_glob};
use super::update_top2;

impl MemoryStore {
    pub fn search_fts(
        &self,
        query: &str,
        scope_uri: &ScopeUri,
        limit: usize,
    ) -> Result<Vec<(String, CandidateKind, f64)>> {
        self.search_fts_multi(query, std::slice::from_ref(scope_uri), limit)
    }

    pub fn search_fts_multi(
        &self,
        query: &str,
        scopes: &[ScopeUri],
        limit: usize,
    ) -> Result<Vec<(String, CandidateKind, f64)>> {
        let Some(fts_expr) = build_safe_fts_query(query) else {
            return Ok(Vec::new());
        };
        self.run_fts_doc_query_multi(&fts_expr, scopes, limit)
    }

    pub fn search_fts_chunks(
        &self,
        query: &str,
        scope_uri: &ScopeUri,
        limit: usize,
        prefer_user_chunks: bool,
    ) -> Result<Vec<(String, CandidateKind, f64, f64)>> {
        self.search_fts_chunks_multi(
            query,
            std::slice::from_ref(scope_uri),
            limit,
            prefer_user_chunks,
        )
    }

    pub fn search_fts_chunks_multi(
        &self,
        query: &str,
        scopes: &[ScopeUri],
        limit: usize,
        prefer_user_chunks: bool,
    ) -> Result<Vec<(String, CandidateKind, f64, f64)>> {
        if scopes.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let Some(fts_expr) = build_safe_fts_query(query) else {
            return Ok(Vec::new());
        };
        let (scope_clause, scope_vals) = build_scopes_clause(scopes, 2);
        let raw_limit = (limit * 6).max(60);
        let mut values = Vec::with_capacity(2 + scope_vals.len());
        values.push(SqlValue::Text(fts_expr));
        values.extend(scope_vals);
        let limit_idx = values.len() + 1;
        values.push(SqlValue::Integer(raw_limit as i64));

        let sql = format!(
            "SELECT record_id, record_kind, is_user_chunk, bm25(fts_chunks) AS rank_score
             FROM fts_chunks
             WHERE fts_chunks MATCH ?1
               AND {scope_clause}
             ORDER BY rank_score ASC
             LIMIT ?{limit_idx}"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(values.iter()), |row| {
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
        self.search_fts_phrases_multi(query, std::slice::from_ref(scope_uri), limit)
    }

    pub fn search_fts_phrases_multi(
        &self,
        query: &str,
        scopes: &[ScopeUri],
        limit: usize,
    ) -> Result<Vec<(String, CandidateKind, f64)>> {
        if scopes.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let Some(phrase_expr) = build_phrase_fts_query(query) else {
            return Ok(Vec::new());
        };
        let (scope_clause, scope_vals) = build_scopes_clause(scopes, 2);
        let raw_limit = (limit * 4).max(40);
        let mut values = Vec::with_capacity(2 + scope_vals.len());
        values.push(SqlValue::Text(phrase_expr.clone()));
        values.extend(scope_vals);
        let limit_idx = values.len() + 1;
        values.push(SqlValue::Integer(raw_limit as i64));

        let mut best: HashMap<(String, CandidateKind), f64> = HashMap::new();
        {
            let sql = format!(
                "SELECT record_id, record_kind, bm25(fts_chunks) AS rank_score
                 FROM fts_chunks
                 WHERE fts_chunks MATCH ?1
                   AND {scope_clause}
                 ORDER BY rank_score ASC
                 LIMIT ?{limit_idx}"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(values.iter()), |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, f64>(2)?,
                ))
            })?;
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

        for (record_id, kind, score) in self.run_fts_doc_query_multi(&phrase_expr, scopes, limit)? {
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

    fn run_fts_doc_query_multi(
        &self,
        fts_expr: &str,
        scopes: &[ScopeUri],
        limit: usize,
    ) -> Result<Vec<(String, CandidateKind, f64)>> {
        if scopes.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let (scope_clause, scope_vals) = build_scopes_clause(scopes, 2);
        let mut values = Vec::with_capacity(2 + scope_vals.len());
        values.push(SqlValue::Text(fts_expr.to_string()));
        values.extend(scope_vals);
        let limit_idx = values.len() + 1;
        values.push(SqlValue::Integer(limit as i64));

        let sql = format!(
            "SELECT record_id, record_kind, bm25(fts_memories) AS rank_score
             FROM fts_memories
             WHERE fts_memories MATCH ?1
               AND {scope_clause}
             ORDER BY rank_score ASC
             LIMIT ?{limit_idx}"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(values.iter()), |row| {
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
        self.grep_literal_multi(
            pattern,
            std::slice::from_ref(scope_uri),
            case_sensitive,
            limit,
        )
    }

    pub fn grep_literal_multi(
        &self,
        pattern: &str,
        scopes: &[ScopeUri],
        case_sensitive: bool,
        limit: usize,
    ) -> Result<Vec<MemoryEvent>> {
        let trimmed = pattern.trim();
        if trimmed.is_empty() || scopes.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let (scope_clause, values) = build_scopes_clause(scopes, 1);
        let sql = format!(
            "SELECT {EVENT_SELECT_COLS}
             FROM memory_events
             WHERE {scope_clause}
             ORDER BY occurred_at DESC, seq_no DESC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(values.iter()), row_to_event)?;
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
