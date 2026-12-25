use chrono::{Duration, Utc};
use rusqlite::{params, params_from_iter, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

use crate::core::domain::{now_iso8601, parse_iso8601, ScopeUri};
use crate::core::error::Result;
use crate::store::{build_scopes_clause, MemoryStore};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StoreStats {
    pub events_total: usize,
    pub events_unconsolidated: usize,
    pub unconsolidated_tokens: usize,
    pub items_active: usize,
    pub items_unverified: usize,
    pub items_contested: usize,
    pub items_standing_rules: usize,
    pub vectors_total: usize,
    pub scopes_total: usize,
}

impl MemoryStore {
    pub fn record_injected_ids(&self, conversation_id: &str, record_ids: &[String]) -> Result<()> {
        if conversation_id.is_empty() || record_ids.is_empty() {
            return Ok(());
        }
        let now = now_iso8601();
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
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
        let mut stmt = self
            .conn
            .prepare("SELECT record_id FROM conversation_injections WHERE conversation_id = ?1")?;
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
        let expires_str = (now + Duration::seconds(ttl_secs.max(1)))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);

        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        let existing: Option<(i64, String)> = tx
            .query_row(
                "SELECT owner_pid, expires_at FROM sleep_leases WHERE lease_key = ?1",
                params![lease_key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;

        if let Some((existing_pid, existing_expires)) = existing {
            let not_expired = parse_iso8601(&existing_expires).is_some_and(|exp| exp > now);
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

    pub fn renew_lease(&self, lease_key: &str, owner_pid: u32, ttl_secs: i64) -> Result<bool> {
        let now = Utc::now();
        let expires_str = (now + Duration::seconds(ttl_secs.max(1)))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let updated = self.conn.execute(
            "UPDATE sleep_leases
             SET expires_at = ?1
             WHERE lease_key = ?2 AND owner_pid = ?3",
            params![expires_str, lease_key, owner_pid as i64],
        )?;
        Ok(updated > 0)
    }

    pub fn release_lease(&self, lease_key: &str, owner_pid: u32) -> Result<()> {
        self.conn.execute(
            "DELETE FROM sleep_leases WHERE lease_key = ?1 AND owner_pid = ?2",
            params![lease_key, owner_pid as i64],
        )?;
        Ok(())
    }

    pub fn store_stats(&self, scopes: Option<&[ScopeUri]>) -> Result<StoreStats> {
        match scopes {
            None => {
                let (events_total, events_unconsolidated, unconsolidated_tokens): (i64, i64, i64) =
                    self.conn.query_row(
                        "SELECT
                            COUNT(*),
                            COALESCE(SUM(CASE WHEN consolidated_at IS NULL THEN 1 ELSE 0 END), 0),
                            COALESCE(SUM(CASE WHEN consolidated_at IS NULL THEN token_estimate ELSE 0 END), 0)
                         FROM memory_events",
                        [],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )?;
                let (items_active, items_unverified, items_contested, items_standing_rules): (
                    i64,
                    i64,
                    i64,
                    i64,
                ) = self.conn.query_row(
                    "SELECT
                        COALESCE(SUM(CASE WHEN status = 'active' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN status = 'active' AND verification_status = 'unverified' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN status = 'contested' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN status = 'active' AND item_type IN ('standing_rule', 'preference') THEN 1 ELSE 0 END), 0)
                     FROM memory_items",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )?;
                let vectors_total: i64 =
                    self.conn
                        .query_row("SELECT COUNT(*) FROM memory_vectors", [], |row| row.get(0))?;
                let scopes_total: i64 = self.conn.query_row(
                    "SELECT COUNT(DISTINCT scope_uri) FROM (
                        SELECT scope_uri FROM memory_events
                        UNION
                        SELECT scope_uri FROM memory_items
                    )",
                    [],
                    |row| row.get(0),
                )?;
                Ok(StoreStats {
                    events_total: events_total.max(0) as usize,
                    events_unconsolidated: events_unconsolidated.max(0) as usize,
                    unconsolidated_tokens: unconsolidated_tokens.max(0) as usize,
                    items_active: items_active.max(0) as usize,
                    items_unverified: items_unverified.max(0) as usize,
                    items_contested: items_contested.max(0) as usize,
                    items_standing_rules: items_standing_rules.max(0) as usize,
                    vectors_total: vectors_total.max(0) as usize,
                    scopes_total: scopes_total.max(0) as usize,
                })
            }
            Some(scope_list) => {
                if scope_list.is_empty() {
                    return Ok(StoreStats::default());
                }
                let (clause, vals) = build_scopes_clause(scope_list, 1);
                let events_sql = format!(
                    "SELECT
                        COUNT(*),
                        COALESCE(SUM(CASE WHEN consolidated_at IS NULL THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN consolidated_at IS NULL THEN token_estimate ELSE 0 END), 0)
                     FROM memory_events
                     WHERE {clause}"
                );
                let (events_total, events_unconsolidated, unconsolidated_tokens): (i64, i64, i64) =
                    self.conn
                        .query_row(&events_sql, params_from_iter(vals.iter()), |row| {
                            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                        })?;

                let items_sql = format!(
                    "SELECT
                        COALESCE(SUM(CASE WHEN status = 'active' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN status = 'active' AND verification_status = 'unverified' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN status = 'contested' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN status = 'active' AND item_type IN ('standing_rule', 'preference') THEN 1 ELSE 0 END), 0)
                     FROM memory_items
                     WHERE {clause}"
                );
                let (items_active, items_unverified, items_contested, items_standing_rules): (
                    i64,
                    i64,
                    i64,
                    i64,
                ) = self
                    .conn
                    .query_row(&items_sql, params_from_iter(vals.iter()), |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                    })?;

                let vectors_sql = format!("SELECT COUNT(*) FROM memory_vectors WHERE {clause}");
                let vectors_total: i64 =
                    self.conn
                        .query_row(&vectors_sql, params_from_iter(vals.iter()), |row| {
                            row.get(0)
                        })?;

                let scopes_sql = format!(
                    "SELECT COUNT(DISTINCT scope_uri) FROM (
                        SELECT scope_uri FROM memory_events WHERE {clause}
                        UNION
                        SELECT scope_uri FROM memory_items WHERE {clause}
                    )"
                );
                let scopes_total: i64 =
                    self.conn
                        .query_row(&scopes_sql, params_from_iter(vals.iter()), |row| row.get(0))?;

                Ok(StoreStats {
                    events_total: events_total.max(0) as usize,
                    events_unconsolidated: events_unconsolidated.max(0) as usize,
                    unconsolidated_tokens: unconsolidated_tokens.max(0) as usize,
                    items_active: items_active.max(0) as usize,
                    items_unverified: items_unverified.max(0) as usize,
                    items_contested: items_contested.max(0) as usize,
                    items_standing_rules: items_standing_rules.max(0) as usize,
                    vectors_total: vectors_total.max(0) as usize,
                    scopes_total: scopes_total.max(0) as usize,
                })
            }
        }
    }
}
