use rusqlite::{params, params_from_iter, types::Value as SqlValue, OptionalExtension};

use crate::core::domain::{ItemType, MemoryItem, ScopeUri};
use crate::core::error::Result;
use crate::store::{build_scopes_clause, row_to_item, scope_params, MemoryStore, ITEM_SELECT_COLS};

impl MemoryStore {
    pub fn get_item(&self, id: &str) -> Result<Option<MemoryItem>> {
        let sql = format!("SELECT {ITEM_SELECT_COLS} FROM memory_items WHERE id = ?1");
        self.conn
            .query_row(&sql, params![id], row_to_item)
            .optional()
            .map_err(Into::into)
    }

    pub fn list_active_standing_rules(
        &self,
        scope_uri: &ScopeUri,
        max_items: usize,
    ) -> Result<Vec<MemoryItem>> {
        self.list_active_standing_rules_multi(std::slice::from_ref(scope_uri), max_items)
    }

    pub fn list_active_standing_rules_multi(
        &self,
        scopes: &[ScopeUri],
        max_items: usize,
    ) -> Result<Vec<MemoryItem>> {
        if scopes.is_empty() || max_items == 0 {
            return Ok(Vec::new());
        }
        let (scope_clause, mut values) = build_scopes_clause(scopes, 1);
        let limit_idx = values.len() + 1;
        values.push(SqlValue::Integer(max_items as i64));
        let sql = format!(
            "SELECT {ITEM_SELECT_COLS}
             FROM memory_items
             WHERE status = 'active'
               AND item_type IN ('standing_rule', 'preference')
               AND {scope_clause}
             ORDER BY
               CASE item_type WHEN 'standing_rule' THEN 0 ELSE 1 END ASC,
               reinforcement_count DESC,
               created_at DESC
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

    pub fn list_all_active_standing_rules(&self, max_items: usize) -> Result<Vec<MemoryItem>> {
        let sql = format!(
            "SELECT {ITEM_SELECT_COLS}
             FROM memory_items
             WHERE status = 'active'
               AND item_type IN ('standing_rule', 'preference')
             ORDER BY
               CASE item_type WHEN 'standing_rule' THEN 0 ELSE 1 END ASC,
               reinforcement_count DESC,
               created_at DESC
             LIMIT ?1"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![max_items as i64], row_to_item)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    pub fn list_active_items_by_type(
        &self,
        scope_uri: &ScopeUri,
        item_type: ItemType,
        limit: usize,
    ) -> Result<Vec<MemoryItem>> {
        let (exact, pattern) = scope_params(scope_uri);
        let sql = format!(
            "SELECT {ITEM_SELECT_COLS}
             FROM memory_items
             WHERE status = 'active'
               AND item_type = ?1
               AND (scope_uri = ?2 OR scope_uri LIKE ?3 ESCAPE '\\')
             ORDER BY created_at DESC
             LIMIT ?4"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(
            params![item_type.as_str(), exact, pattern, limit as i64],
            row_to_item,
        )?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    pub fn list_active_items_by_type_all_scopes(
        &self,
        item_type: ItemType,
        limit: usize,
    ) -> Result<Vec<MemoryItem>> {
        let sql = format!(
            "SELECT {ITEM_SELECT_COLS}
             FROM memory_items
             WHERE status = 'active'
               AND item_type = ?1
             ORDER BY created_at ASC
             LIMIT ?2"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![item_type.as_str(), limit as i64], row_to_item)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    pub fn list_entity_ids_for_item(&self, item_id: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT target_id FROM memory_links
             WHERE source_id = ?1 AND relation = 'mentions'",
        )?;
        let rows = stmt.query_map(params![item_id], |row| row.get::<_, String>(0))?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(row?);
        }
        Ok(ids)
    }
}
