use rusqlite::params;
use std::collections::{HashMap, HashSet};

use crate::core::domain::{normalize_vector, now_iso8601, CandidateKind, MemoryEvent, ScopeUri};
use crate::core::error::{ElingError, Result};
use crate::store::{row_to_event, scope_params, MemoryStore};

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
            .filter(|t| t.len() >= 3)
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
