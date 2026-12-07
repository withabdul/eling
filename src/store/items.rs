use rusqlite::{params, params_from_iter, types::Value as SqlValue, OptionalExtension};
use uuid::Uuid;

use crate::core::domain::{
    now_iso8601, CandidateKind, Entity, ItemStatus, ItemType, MemoryItem, MemoryLink,
    NewMemoryItem, RelationKind, ScopeUri,
};
use crate::core::error::{ElingError, Result};
use crate::core::governance::{
    detect_poisoning_pattern, requires_shared_verification, trust_domain_key,
};
use crate::store::{
    build_scopes_clause, parse_scope_column, row_to_item, scope_params, MemoryStore,
    ITEM_SELECT_COLS,
};

impl MemoryStore {
    pub fn insert_item(&self, input: NewMemoryItem) -> Result<MemoryItem> {
        let content_trimmed = input.content.trim();
        if content_trimmed.is_empty() {
            return Err(ElingError::InvalidInput(
                "memory item content cannot be empty".to_string(),
            ));
        }

        if let Some(pattern) = detect_poisoning_pattern(content_trimmed) {
            return Err(ElingError::InvalidInput(format!(
                "memory item rejected by anti-poisoning guard (matched '{pattern}')"
            )));
        }

        if requires_shared_verification(&input.scope_uri, input.item_type)
            && !input.verification_status.is_verified()
        {
            return Err(ElingError::InvalidInput(format!(
                "{} in {} requires tool_verified or user_confirmed verification",
                input.item_type.as_str(),
                input.scope_uri.as_str()
            )));
        }

        let id = format!("itm_{}", Uuid::new_v4().simple());
        let created_at = now_iso8601();
        let valid_from = input.valid_from.unwrap_or_else(|| created_at.clone());
        let source_json = serde_json::to_string(&input.source_event_ids)?;
        let author_id = if input.author_id.trim().is_empty() {
            "me".to_string()
        } else {
            input.author_id.trim().to_string()
        };

        let tx = self.conn.unchecked_transaction()?;
        if let Some(ref old_id) = input.supersedes_id {
            tx.execute(
                "UPDATE memory_items
                 SET status = ?1, valid_to = COALESCE(valid_to, ?2)
                 WHERE id = ?3",
                params![ItemStatus::Superseded.as_str(), valid_from, old_id],
            )?;
            let link_id = format!("lnk_{}", Uuid::new_v4().simple());
            tx.execute(
                "INSERT INTO memory_links (id, source_id, target_id, relation, scope_uri, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    link_id,
                    id,
                    old_id,
                    RelationKind::Supersedes.as_str(),
                    input.scope_uri.as_str(),
                    created_at,
                ],
            )?;
        }

        tx.execute(
            "INSERT INTO memory_items (
                id, item_type, scope_uri, author_id, content, source_event_ids,
                valid_from, valid_to, status, supersedes_id, confidence,
                reinforcement_count, last_accessed_at, created_at, verification_status
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, NULL, ?12, ?13)",
            params![
                id,
                input.item_type.as_str(),
                input.scope_uri.as_str(),
                author_id,
                input.content,
                source_json,
                valid_from,
                input.valid_to,
                ItemStatus::Active.as_str(),
                input.supersedes_id,
                input.confidence,
                created_at,
                input.verification_status.as_str(),
            ],
        )?;

        tx.execute(
            "INSERT INTO fts_memories (record_id, record_kind, scope_uri, content)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                id,
                CandidateKind::CuratedItem.as_str(),
                input.scope_uri.as_str(),
                input.content,
            ],
        )?;
        tx.commit()?;

        if input.verification_status.is_verified() {
            let domain = trust_domain_key(&input.scope_uri, input.item_type);
            let _ = self.record_trust_outcome(&author_id, &domain, true);
        }

        Ok(MemoryItem {
            id,
            item_type: input.item_type,
            scope_uri: input.scope_uri,
            author_id,
            content: input.content,
            source_event_ids: input.source_event_ids,
            valid_from,
            valid_to: input.valid_to,
            status: ItemStatus::Active,
            supersedes_id: input.supersedes_id,
            confidence: input.confidence,
            reinforcement_count: 0,
            last_accessed_at: None,
            created_at,
            verification_status: input.verification_status,
        })
    }

    pub fn get_item(&self, id: &str) -> Result<Option<MemoryItem>> {
        let sql = format!("SELECT {ITEM_SELECT_COLS} FROM memory_items WHERE id = ?1");
        self.conn
            .query_row(&sql, params![id], row_to_item)
            .optional()
            .map_err(Into::into)
    }

    pub fn mark_contested(
        &self,
        item_a_id: &str,
        item_b_id: &str,
        scope_uri: &ScopeUri,
    ) -> Result<()> {
        let created_at = now_iso8601();
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE memory_items SET status = ?1 WHERE id IN (?2, ?3)",
            params![ItemStatus::Contested.as_str(), item_a_id, item_b_id],
        )?;
        let link_id = format!("lnk_{}", Uuid::new_v4().simple());
        tx.execute(
            "INSERT INTO memory_links (id, source_id, target_id, relation, scope_uri, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                link_id,
                item_a_id,
                item_b_id,
                RelationKind::Contradicts.as_str(),
                scope_uri.as_str(),
                created_at,
            ],
        )?;
        tx.commit()?;
        Ok(())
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

    pub fn touch_items(&self, item_ids: &[String]) -> Result<()> {
        if item_ids.is_empty() {
            return Ok(());
        }
        let now = now_iso8601();
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE memory_items
                 SET reinforcement_count = reinforcement_count + 1,
                     last_accessed_at = ?1
                 WHERE id = ?2",
            )?;
            for id in item_ids {
                stmt.execute(params![now, id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_entity(
        &self,
        name: &str,
        entity_type: &str,
        scope_uri: &ScopeUri,
    ) -> Result<Entity> {
        let canonical = name.trim();
        if canonical.is_empty() {
            return Err(ElingError::InvalidInput(
                "entity name cannot be empty".to_string(),
            ));
        }
        if let Some(existing) = self
            .conn
            .query_row(
                "SELECT id, name, entity_type, scope_uri, created_at
                 FROM memory_entities
                 WHERE name = ?1 AND scope_uri = ?2",
                params![canonical, scope_uri.as_str()],
                |row| {
                    let scope_str: String = row.get(3)?;
                    Ok(Entity {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        entity_type: row.get(2)?,
                        scope_uri: parse_scope_column(3, &scope_str)?,
                        created_at: row.get(4)?,
                    })
                },
            )
            .optional()?
        {
            return Ok(existing);
        }

        let id = format!("ent_{}", Uuid::new_v4().simple());
        let created_at = now_iso8601();
        self.conn.execute(
            "INSERT INTO memory_entities (id, name, entity_type, scope_uri, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, canonical, entity_type, scope_uri.as_str(), created_at],
        )?;
        Ok(Entity {
            id,
            name: canonical.to_string(),
            entity_type: entity_type.to_string(),
            scope_uri: scope_uri.clone(),
            created_at,
        })
    }

    pub fn add_link(
        &self,
        source_id: &str,
        target_id: &str,
        relation: RelationKind,
        scope_uri: &ScopeUri,
    ) -> Result<MemoryLink> {
        let id = format!("lnk_{}", Uuid::new_v4().simple());
        let created_at = now_iso8601();
        self.conn.execute(
            "INSERT INTO memory_links (id, source_id, target_id, relation, scope_uri, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                source_id,
                target_id,
                relation.as_str(),
                scope_uri.as_str(),
                created_at,
            ],
        )?;
        Ok(MemoryLink {
            id,
            source_id: source_id.to_string(),
            target_id: target_id.to_string(),
            relation,
            scope_uri: scope_uri.clone(),
            created_at,
        })
    }

    pub fn repair_stale_descendants(&self, superseded_event_id: &str) -> Result<usize> {
        let mut stale_ids = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT id, source_event_ids FROM memory_items WHERE status = 'active'")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (item_id, sources_raw) = row?;
                let sources: Vec<String> = match serde_json::from_str(&sources_raw) {
                    Ok(parsed) => parsed,
                    Err(err) => {
                        eprintln!(
                            "eling warning: malformed source_event_ids for item {item_id}: {err}"
                        );
                        continue;
                    }
                };
                if sources.iter().any(|s| s == superseded_event_id) {
                    stale_ids.push(item_id);
                }
            }
        }
        if stale_ids.is_empty() {
            return Ok(0);
        }
        let now = now_iso8601();
        let tx = self.conn.unchecked_transaction()?;
        for id in &stale_ids {
            tx.execute(
                "UPDATE memory_items
                 SET status = ?1, valid_to = COALESCE(valid_to, ?2)
                 WHERE id = ?3",
                params![ItemStatus::Superseded.as_str(), now, id],
            )?;
        }
        tx.commit()?;
        Ok(stale_ids.len())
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

    pub fn supersede_items(
        &self,
        old_ids: &[String],
        replacement_id: &str,
        scope_uri: &ScopeUri,
        valid_to: &str,
    ) -> Result<usize> {
        if old_ids.is_empty() {
            return Ok(0);
        }
        let created_at = now_iso8601();
        let mut count = 0;
        let tx = self.conn.unchecked_transaction()?;
        for old_id in old_ids {
            count += tx.execute(
                "UPDATE memory_items
                 SET status = ?1, valid_to = COALESCE(valid_to, ?2)
                 WHERE id = ?3 AND status = 'active'",
                params![ItemStatus::Superseded.as_str(), valid_to, old_id],
            )?;
            let link_id = format!("lnk_{}", Uuid::new_v4().simple());
            tx.execute(
                "INSERT INTO memory_links (id, source_id, target_id, relation, scope_uri, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    link_id,
                    replacement_id,
                    old_id,
                    RelationKind::Supersedes.as_str(),
                    scope_uri.as_str(),
                    created_at,
                ],
            )?;
        }
        tx.commit()?;
        Ok(count)
    }

    pub fn decay_stale_items(
        &self,
        stale_before_iso: &str,
        decay_factor: f64,
        archive_threshold: f64,
    ) -> Result<usize> {
        let mut targets: Vec<(String, f64)> = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT id, confidence
                 FROM memory_items
                 WHERE status = 'active'
                   AND reinforcement_count = 0
                   AND COALESCE(last_accessed_at, created_at) < ?1
                   AND NOT (
                       verification_status = 'user_confirmed'
                       AND item_type IN ('standing_rule', 'preference')
                   )",
            )?;
            let rows = stmt.query_map(params![stale_before_iso], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, f64>(1)?))
            })?;
            for row in rows {
                targets.push(row?);
            }
        }
        if targets.is_empty() {
            return Ok(0);
        }
        let now = now_iso8601();
        let tx = self.conn.unchecked_transaction()?;
        for (id, conf) in &targets {
            let next_conf = (conf * decay_factor).clamp(0.0, 1.0);
            if next_conf < archive_threshold {
                tx.execute(
                    "UPDATE memory_items
                     SET confidence = ?1, status = ?2, valid_to = COALESCE(valid_to, ?3)
                     WHERE id = ?4",
                    params![next_conf, ItemStatus::Superseded.as_str(), now, id],
                )?;
            } else {
                tx.execute(
                    "UPDATE memory_items SET confidence = ?1 WHERE id = ?2",
                    params![next_conf, id],
                )?;
            }
        }
        tx.commit()?;
        Ok(targets.len())
    }

    pub fn purge_items_by_ids(&self, item_ids: &[String]) -> Result<usize> {
        if item_ids.is_empty() {
            return Ok(0);
        }
        let mut deleted = 0;
        let tx = self.conn.unchecked_transaction()?;
        for id in item_ids {
            deleted += tx.execute("DELETE FROM memory_items WHERE id = ?1", params![id])?;
            tx.execute("DELETE FROM fts_memories WHERE record_id = ?1", params![id])?;
            tx.execute("DELETE FROM fts_chunks WHERE record_id = ?1", params![id])?;
            tx.execute(
                "DELETE FROM memory_vectors WHERE record_id = ?1",
                params![id],
            )?;
            tx.execute(
                "DELETE FROM memory_chunk_vectors WHERE record_id = ?1",
                params![id],
            )?;
            tx.execute(
                "DELETE FROM memory_links WHERE source_id = ?1 OR target_id = ?1",
                params![id],
            )?;
            tx.execute(
                "DELETE FROM conversation_injections WHERE record_id = ?1",
                params![id],
            )?;
        }
        tx.commit()?;
        Ok(deleted)
    }
}
