use rusqlite::{params, params_from_iter, types::Value as SqlValue};

use crate::core::domain::{MemoryItem, ScopeUri};
use crate::core::error::Result;
use crate::store::{build_scopes_clause, row_to_item, MemoryStore, ITEM_SELECT_COLS};

use super::types::{ItemInspection, ReviewFilter, ReviewListMode};

impl MemoryStore {
    pub fn list_review_items_multi(
        &self,
        scopes: &[ScopeUri],
        filter: &ReviewFilter,
        limit: usize,
    ) -> Result<Vec<MemoryItem>> {
        if scopes.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let (scope_clause, mut values) = build_scopes_clause(scopes, 1);
        let mut conditions = vec![scope_clause];

        match filter.mode {
            ReviewListMode::Review => {
                conditions.push(
                    "(status = 'contested' OR (status = 'active' AND verification_status = 'unverified'))"
                        .to_string(),
                );
            }
            ReviewListMode::Unverified => {
                conditions.push("status IN ('active', 'contested')".to_string());
                conditions.push("verification_status = 'unverified'".to_string());
            }
            ReviewListMode::Contested => {
                conditions.push("status = 'contested'".to_string());
            }
            ReviewListMode::Active => {
                conditions.push("status = 'active'".to_string());
            }
            ReviewListMode::All => {
                conditions.push("status != 'deleted'".to_string());
            }
        }

        if let Some(item_type) = filter.item_type {
            let idx = values.len() + 1;
            values.push(SqlValue::Text(item_type.as_str().to_string()));
            conditions.push(format!("item_type = ?{idx}"));
        }
        if let Some(ref author) = filter.author_id {
            let trimmed = author.trim();
            if !trimmed.is_empty() {
                let idx = values.len() + 1;
                values.push(SqlValue::Text(trimmed.to_string()));
                conditions.push(format!("author_id = ?{idx}"));
            }
        }

        let limit_idx = values.len() + 1;
        values.push(SqlValue::Integer(limit as i64));

        let sql = format!(
            "SELECT {ITEM_SELECT_COLS}
             FROM memory_items
             WHERE {}
             ORDER BY
               CASE status WHEN 'contested' THEN 0 WHEN 'active' THEN 1 ELSE 2 END ASC,
               CASE verification_status WHEN 'unverified' THEN 0 WHEN 'tool_verified' THEN 1 ELSE 2 END ASC,
               created_at DESC
             LIMIT ?{limit_idx}",
            conditions.join(" AND ")
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(values.iter()), row_to_item)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    pub fn inspect_item(&self, item_id: &str) -> Result<Option<ItemInspection>> {
        let Some(item) = self.get_item(item_id)? else {
            return Ok(None);
        };

        let mut source_events = Vec::new();
        for evt_id in &item.source_event_ids {
            if let Some(evt) = self.get_event(evt_id)? {
                source_events.push(evt);
            }
        }

        let conflict_ids = self.list_contradicting_item_ids(item_id)?;
        let mut conflicting_items = Vec::new();
        for cid in conflict_ids {
            if let Some(other) = self.get_item(&cid)? {
                conflicting_items.push(other);
            }
        }

        let supersedes_item = match item.supersedes_id.as_deref() {
            Some(old_id) => self.get_item(old_id)?,
            None => None,
        };

        let mut superseded_by = Vec::new();
        {
            let sql = format!(
                "SELECT {ITEM_SELECT_COLS}
                 FROM memory_items
                 WHERE supersedes_id = ?1
                    OR id IN (
                        SELECT source_id FROM memory_links
                        WHERE target_id = ?1 AND relation = 'supersedes'
                    )
                 ORDER BY created_at DESC"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(params![item_id], row_to_item)?;
            for row in rows {
                superseded_by.push(row?);
            }
        }

        let mut entities = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT e.name
                 FROM memory_links l
                 JOIN memory_entities e ON e.id = l.target_id
                 WHERE l.source_id = ?1 AND l.relation = 'mentions'
                 ORDER BY e.name ASC",
            )?;
            let rows = stmt.query_map(params![item_id], |r| r.get::<_, String>(0))?;
            for row in rows {
                entities.push(row?);
            }
        }

        Ok(Some(ItemInspection {
            item,
            source_events,
            conflicting_items,
            supersedes_item,
            superseded_by,
            entities,
        }))
    }
}
