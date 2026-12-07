use chrono::Utc;
use rusqlite::{params, params_from_iter, types::Value as SqlValue, OptionalExtension};

use crate::core::domain::{now_iso8601, ItemStatus, MemoryItem, ScopeUri};
use crate::core::error::Result;
use crate::core::governance::{
    detect_poisoning_pattern, effective_trust, next_trust_score, trust_domain_key,
    AuthorTrustRecord, BASELINE_TRUST,
};
use crate::store::{build_scopes_clause, row_to_item, MemoryStore, ITEM_SELECT_COLS};

impl MemoryStore {
    pub fn get_effective_trust(&self, author_id: &str, domain: &str) -> Result<f64> {
        let row: Option<(f64, String)> = self
            .conn
            .query_row(
                "SELECT trust_score, updated_at
                 FROM author_trust
                 WHERE author_id = ?1 AND domain = ?2",
                params![author_id, domain],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match row {
            Some((score, updated_at)) => Ok(effective_trust(score, &updated_at, Utc::now())),
            None => Ok(BASELINE_TRUST),
        }
    }

    pub fn record_trust_outcome(
        &self,
        author_id: &str,
        domain: &str,
        verified_success: bool,
    ) -> Result<AuthorTrustRecord> {
        let author = if author_id.trim().is_empty() {
            "me"
        } else {
            author_id.trim()
        };
        let now = Utc::now();
        let now_str = now_iso8601();

        let existing: Option<(f64, i64, i64, String)> = self
            .conn
            .query_row(
                "SELECT trust_score, verified_count, failure_count, updated_at
                 FROM author_trust
                 WHERE author_id = ?1 AND domain = ?2",
                params![author, domain],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;

        let (current_effective, mut verified_count, mut failure_count) = match existing {
            Some((score, vc, fc, updated_at)) => (effective_trust(score, &updated_at, now), vc, fc),
            None => (BASELINE_TRUST, 0, 0),
        };

        let next_score = next_trust_score(current_effective, verified_success);
        if verified_success {
            verified_count += 1;
        } else {
            failure_count += 1;
        }

        self.conn.execute(
            "INSERT INTO author_trust (
                author_id, domain, trust_score, verified_count, failure_count, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(author_id, domain) DO UPDATE SET
                trust_score = excluded.trust_score,
                verified_count = excluded.verified_count,
                failure_count = excluded.failure_count,
                updated_at = excluded.updated_at",
            params![
                author,
                domain,
                next_score,
                verified_count,
                failure_count,
                now_str
            ],
        )?;

        Ok(AuthorTrustRecord {
            author_id: author.to_string(),
            domain: domain.to_string(),
            trust_score: next_score,
            verified_count,
            failure_count,
            updated_at: now_str,
        })
    }

    pub fn list_author_trust(&self, limit: usize) -> Result<Vec<AuthorTrustRecord>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let now = Utc::now();
        let mut stmt = self.conn.prepare(
            "SELECT author_id, domain, trust_score, verified_count, failure_count, updated_at
             FROM author_trust
             ORDER BY trust_score DESC, author_id ASC, domain ASC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, f64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?;
        let mut records = Vec::new();
        for row in rows {
            let (author_id, domain, raw_score, verified_count, failure_count, updated_at) = row?;
            let trust_score = effective_trust(raw_score, &updated_at, now);
            records.push(AuthorTrustRecord {
                author_id,
                domain,
                trust_score,
                verified_count,
                failure_count,
                updated_at,
            });
        }
        Ok(records)
    }

    pub fn list_contested_items_multi(
        &self,
        scopes: &[ScopeUri],
        limit: usize,
    ) -> Result<Vec<MemoryItem>> {
        if scopes.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let (scope_clause, mut values) = build_scopes_clause(scopes, 1);
        let limit_idx = values.len() + 1;
        values.push(SqlValue::Integer(limit as i64));
        let sql = format!(
            "SELECT {ITEM_SELECT_COLS}
             FROM memory_items
             WHERE status = 'contested'
               AND {scope_clause}
             ORDER BY valid_from DESC, created_at DESC
             LIMIT ?{limit_idx}"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(values.iter()), row_to_item)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    pub fn quarantine_poisoned_items(&self, limit: usize) -> Result<usize> {
        if limit == 0 {
            return Ok(0);
        }
        let sql = format!(
            "SELECT {ITEM_SELECT_COLS}
             FROM memory_items
             WHERE status IN ('active', 'contested')
             ORDER BY created_at DESC
             LIMIT ?1"
        );
        let mut candidates = Vec::new();
        {
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(params![limit as i64], row_to_item)?;
            for row in rows {
                let item = row?;
                if detect_poisoning_pattern(&item.content).is_some() {
                    candidates.push(item);
                }
            }
        }
        if candidates.is_empty() {
            return Ok(0);
        }

        let now = now_iso8601();
        let tx = self.conn.unchecked_transaction()?;
        for item in &candidates {
            tx.execute(
                "UPDATE memory_items
                 SET status = ?1, valid_to = COALESCE(valid_to, ?2)
                 WHERE id = ?3",
                params![ItemStatus::Deleted.as_str(), now, item.id],
            )?;
            tx.execute(
                "DELETE FROM fts_memories WHERE record_id = ?1",
                params![item.id],
            )?;
            tx.execute(
                "DELETE FROM fts_chunks WHERE record_id = ?1",
                params![item.id],
            )?;
            tx.execute(
                "DELETE FROM memory_vectors WHERE record_id = ?1",
                params![item.id],
            )?;
            tx.execute(
                "DELETE FROM memory_chunk_vectors WHERE record_id = ?1",
                params![item.id],
            )?;
            tx.execute(
                "DELETE FROM memory_links WHERE source_id = ?1 OR target_id = ?1",
                params![item.id],
            )?;
            tx.execute(
                "DELETE FROM conversation_injections WHERE record_id = ?1",
                params![item.id],
            )?;
        }
        tx.commit()?;

        for item in &candidates {
            let domain = trust_domain_key(&item.scope_uri, item.item_type);
            let _ = self.record_trust_outcome(&item.author_id, &domain, false);
        }

        Ok(candidates.len())
    }
}
