use rusqlite::{params, params_from_iter};
use serde::Serialize;
use std::collections::BTreeMap;

use crate::core::chunking::{chunk_event_content, format_fts_date_tokens};
use crate::core::domain::{estimate_tokens, sha256_hex, ActorRole, CandidateKind, ScopeUri};
use crate::core::error::Result;
use crate::core::redact::RedactionConfig;
use crate::store::{build_scopes_clause, MemoryStore};

#[derive(Debug, Clone, Default, Serialize)]
pub struct DbRedactionReport {
    pub dry_run: bool,
    pub scopes: Vec<String>,
    pub scanned_events: usize,
    pub redacted_events: usize,
    pub scanned_items: usize,
    pub redacted_items: usize,
    pub total_replacements: usize,
    pub counts_by_kind: BTreeMap<String, usize>,
    pub cleared_vectors: usize,
    pub rules_synced: bool,
}

struct EventRow {
    id: String,
    scope_uri: String,
    author_id: String,
    actor_role: String,
    content_raw: String,
    occurred_at: String,
}

struct ItemRow {
    id: String,
    scope_uri: String,
    content: String,
}

impl MemoryStore {
    pub fn redact_existing(
        &self,
        scopes: Option<&[ScopeUri]>,
        apply: bool,
        config: &RedactionConfig,
    ) -> Result<DbRedactionReport> {
        let mut report = DbRedactionReport {
            dry_run: !apply,
            scopes: match scopes {
                Some(list) => list.iter().map(|s| s.as_str().to_string()).collect(),
                None => vec!["all".to_string()],
            },
            ..DbRedactionReport::default()
        };

        let events = self.load_events_for_redaction(scopes)?;
        let items = self.load_items_for_redaction(scopes)?;
        report.scanned_events = events.len();
        report.scanned_items = items.len();

        let mut updated_events: Vec<(EventRow, String)> = Vec::new();
        for row in events {
            let outcome = config.redact(&row.content_raw);
            if outcome.was_redacted() {
                report.redacted_events += 1;
                report.total_replacements += outcome.total_replacements;
                merge_counts(&mut report.counts_by_kind, &outcome.counts_by_kind);
                updated_events.push((row, outcome.text));
            }
        }

        let mut updated_items: Vec<(ItemRow, String)> = Vec::new();
        for row in items {
            let outcome = config.redact(&row.content);
            if outcome.was_redacted() {
                report.redacted_items += 1;
                report.total_replacements += outcome.total_replacements;
                merge_counts(&mut report.counts_by_kind, &outcome.counts_by_kind);
                updated_items.push((row, outcome.text));
            }
        }

        if !apply || (updated_events.is_empty() && updated_items.is_empty()) {
            return Ok(report);
        }

        let tx = self.conn.unchecked_transaction()?;
        for (row, new_content) in updated_events {
            let sha256 = sha256_hex(&new_content);
            let token_estimate = estimate_tokens(&new_content);
            tx.execute(
                "UPDATE memory_events
                 SET content_raw = ?1, sha256 = ?2, token_estimate = ?3
                 WHERE id = ?4",
                params![new_content, sha256, token_estimate, row.id],
            )?;
            tx.execute(
                "DELETE FROM fts_memories WHERE record_id = ?1",
                params![row.id],
            )?;
            let date_tokens = format_fts_date_tokens(&row.occurred_at);
            let fts_content = if date_tokens.is_empty() {
                new_content.clone()
            } else {
                format!("{new_content}\n{date_tokens}")
            };
            tx.execute(
                "INSERT INTO fts_memories (record_id, record_kind, scope_uri, content)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    row.id,
                    CandidateKind::RawEvent.as_str(),
                    row.scope_uri,
                    fts_content,
                ],
            )?;
            tx.execute(
                "DELETE FROM fts_chunks WHERE record_id = ?1",
                params![row.id],
            )?;
            let is_user_author = ActorRole::parse(&row.actor_role) == ActorRole::User
                && !row.author_id.eq_ignore_ascii_case("session");
            let chunks = chunk_event_content(&new_content, Some(&row.occurred_at));
            if !chunks.is_empty() {
                let mut chunk_stmt = tx.prepare(
                    "INSERT INTO fts_chunks (
                        record_id, chunk_index, record_kind, scope_uri, is_user_chunk, content
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )?;
                for chunk in &chunks {
                    let is_user_chunk = chunk.is_user_digest || is_user_author;
                    chunk_stmt.execute(params![
                        row.id,
                        chunk.chunk_index as i64,
                        CandidateKind::RawEvent.as_str(),
                        row.scope_uri,
                        i64::from(is_user_chunk),
                        chunk.fts_text,
                    ])?;
                }
            }
            report.cleared_vectors += tx.execute(
                "DELETE FROM memory_vectors WHERE record_id = ?1",
                params![row.id],
            )?;
            report.cleared_vectors += tx.execute(
                "DELETE FROM memory_chunk_vectors WHERE record_id = ?1",
                params![row.id],
            )?;
        }

        for (row, new_content) in updated_items {
            tx.execute(
                "UPDATE memory_items SET content = ?1 WHERE id = ?2",
                params![new_content, row.id],
            )?;
            tx.execute(
                "DELETE FROM fts_memories WHERE record_id = ?1",
                params![row.id],
            )?;
            tx.execute(
                "INSERT INTO fts_memories (record_id, record_kind, scope_uri, content)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    row.id,
                    CandidateKind::CuratedItem.as_str(),
                    row.scope_uri,
                    new_content,
                ],
            )?;
            report.cleared_vectors += tx.execute(
                "DELETE FROM memory_vectors WHERE record_id = ?1",
                params![row.id],
            )?;
            report.cleared_vectors += tx.execute(
                "DELETE FROM memory_chunk_vectors WHERE record_id = ?1",
                params![row.id],
            )?;
        }

        tx.commit()?;
        Ok(report)
    }

    fn load_events_for_redaction(&self, scopes: Option<&[ScopeUri]>) -> Result<Vec<EventRow>> {
        let mut out = Vec::new();
        match scopes {
            Some(list) => {
                if list.is_empty() {
                    return Ok(out);
                }
                let (scope_clause, values) = build_scopes_clause(list, 1);
                let sql = format!(
                    "SELECT id, scope_uri, author_id, actor_role, content_raw, occurred_at
                     FROM memory_events
                     WHERE {scope_clause}
                     ORDER BY seq_no ASC"
                );
                let mut stmt = self.conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(values.iter()), |row| {
                    Ok(EventRow {
                        id: row.get(0)?,
                        scope_uri: row.get(1)?,
                        author_id: row.get(2)?,
                        actor_role: row.get(3)?,
                        content_raw: row.get(4)?,
                        occurred_at: row.get(5)?,
                    })
                })?;
                for row in rows {
                    out.push(row?);
                }
            }
            None => {
                let mut stmt = self.conn.prepare(
                    "SELECT id, scope_uri, author_id, actor_role, content_raw, occurred_at
                     FROM memory_events
                     ORDER BY seq_no ASC",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok(EventRow {
                        id: row.get(0)?,
                        scope_uri: row.get(1)?,
                        author_id: row.get(2)?,
                        actor_role: row.get(3)?,
                        content_raw: row.get(4)?,
                        occurred_at: row.get(5)?,
                    })
                })?;
                for row in rows {
                    out.push(row?);
                }
            }
        }
        Ok(out)
    }

    fn load_items_for_redaction(&self, scopes: Option<&[ScopeUri]>) -> Result<Vec<ItemRow>> {
        let mut out = Vec::new();
        match scopes {
            Some(list) => {
                if list.is_empty() {
                    return Ok(out);
                }
                let (scope_clause, values) = build_scopes_clause(list, 1);
                let sql = format!(
                    "SELECT id, scope_uri, content
                     FROM memory_items
                     WHERE {scope_clause}"
                );
                let mut stmt = self.conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(values.iter()), |row| {
                    Ok(ItemRow {
                        id: row.get(0)?,
                        scope_uri: row.get(1)?,
                        content: row.get(2)?,
                    })
                })?;
                for row in rows {
                    out.push(row?);
                }
            }
            None => {
                let mut stmt = self
                    .conn
                    .prepare("SELECT id, scope_uri, content FROM memory_items")?;
                let rows = stmt.query_map([], |row| {
                    Ok(ItemRow {
                        id: row.get(0)?,
                        scope_uri: row.get(1)?,
                        content: row.get(2)?,
                    })
                })?;
                for row in rows {
                    out.push(row?);
                }
            }
        }
        Ok(out)
    }
}

fn merge_counts(target: &mut BTreeMap<String, usize>, source: &BTreeMap<String, usize>) {
    for (k, v) in source {
        *target.entry(k.clone()).or_insert(0) += v;
    }
}
