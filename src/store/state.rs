use chrono::{Duration, Utc};
use rusqlite::{params, OptionalExtension};
use std::collections::HashSet;

use crate::core::domain::{now_iso8601, parse_iso8601};
use crate::core::error::Result;
use crate::store::MemoryStore;

impl MemoryStore {
    pub fn record_injected_ids(&self, conversation_id: &str, record_ids: &[String]) -> Result<()> {
        if conversation_id.is_empty() || record_ids.is_empty() {
            return Ok(());
        }
        let now = now_iso8601();
        let tx = self.conn.unchecked_transaction()?;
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

        let tx = self.conn.unchecked_transaction()?;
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

    pub fn release_lease(&self, lease_key: &str, owner_pid: u32) -> Result<()> {
        self.conn.execute(
            "DELETE FROM sleep_leases WHERE lease_key = ?1 AND owner_pid = ?2",
            params![lease_key, owner_pid as i64],
        )?;
        Ok(())
    }
}
