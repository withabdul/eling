use rusqlite::{params, params_from_iter, types::Value as SqlValue};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use uuid::Uuid;

use crate::core::domain::{
    now_iso8601, CandidateKind, ItemStatus, ItemType, MemoryEvent, MemoryItem, RelationKind,
    ScopeUri, VerificationStatus,
};
use crate::core::error::{ElingError, Result};
use crate::core::governance::{
    detect_poisoning_pattern, requires_shared_verification, trust_domain_key,
};
use crate::store::search::decode_f32_le_bytes;
use crate::store::{build_scopes_clause, row_to_item, MemoryStore, ITEM_SELECT_COLS};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewListMode {
    #[default]
    Review,
    Unverified,
    Contested,
    Active,
    All,
}

impl ReviewListMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "review" | "pending" => Some(Self::Review),
            "unverified" => Some(Self::Unverified),
            "contested" | "conflicts" => Some(Self::Contested),
            "active" => Some(Self::Active),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ReviewFilter {
    pub mode: ReviewListMode,
    pub item_type: Option<ItemType>,
    pub author_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemInspection {
    pub item: MemoryItem,
    pub source_events: Vec<MemoryEvent>,
    pub conflicting_items: Vec<MemoryItem>,
    pub supersedes_item: Option<MemoryItem>,
    pub superseded_by: Vec<MemoryItem>,
    pub entities: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RejectOutcome {
    pub item_id: String,
    pub purged: bool,
    pub status: ItemStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConflictResolutionReport {
    pub winner: MemoryItem,
    pub superseded_ids: Vec<String>,
}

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

    pub fn approve_item(
        &self,
        item_id: &str,
        new_content: Option<&str>,
        new_type: Option<ItemType>,
    ) -> Result<MemoryItem> {
        let existing = self
            .get_item(item_id)?
            .ok_or_else(|| ElingError::InvalidInput(format!("memory item not found: {item_id}")))?;
        if existing.status == ItemStatus::Deleted {
            return Err(ElingError::InvalidInput(format!(
                "cannot approve deleted item: {item_id}"
            )));
        }

        let final_content = match new_content {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(ElingError::InvalidInput(
                        "memory item content cannot be empty".to_string(),
                    ));
                }
                trimmed.to_string()
            }
            None => existing.content.clone(),
        };
        if let Some(pattern) = detect_poisoning_pattern(&final_content) {
            return Err(ElingError::InvalidInput(format!(
                "memory item rejected by anti-poisoning guard (matched '{pattern}')"
            )));
        }

        let final_type = new_type.unwrap_or(existing.item_type);
        let next_conf = existing.confidence.max(0.95).clamp(0.0, 1.0);
        let content_changed = final_content != existing.content;

        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE memory_items
             SET content = ?1,
                 item_type = ?2,
                 status = ?3,
                 valid_to = NULL,
                 verification_status = ?4,
                 confidence = ?5
             WHERE id = ?6",
            params![
                final_content,
                final_type.as_str(),
                ItemStatus::Active.as_str(),
                VerificationStatus::UserConfirmed.as_str(),
                next_conf,
                item_id,
            ],
        )?;
        if content_changed || existing.status != ItemStatus::Active {
            tx.execute(
                "DELETE FROM fts_memories WHERE record_id = ?1",
                params![item_id],
            )?;
            tx.execute(
                "INSERT INTO fts_memories (record_id, record_kind, scope_uri, content)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    item_id,
                    CandidateKind::CuratedItem.as_str(),
                    existing.scope_uri.as_str(),
                    final_content,
                ],
            )?;
        }
        if content_changed {
            tx.execute(
                "DELETE FROM memory_vectors WHERE record_id = ?1",
                params![item_id],
            )?;
        }
        tx.commit()?;

        let domain = trust_domain_key(&existing.scope_uri, final_type);
        let _ = self.record_trust_outcome(&existing.author_id, &domain, true);

        self.get_item(item_id)?
            .ok_or_else(|| ElingError::InvalidInput(format!("memory item not found: {item_id}")))
    }

    pub fn edit_item(
        &self,
        item_id: &str,
        new_content: Option<&str>,
        new_type: Option<ItemType>,
        new_verification: Option<VerificationStatus>,
    ) -> Result<MemoryItem> {
        let existing = self
            .get_item(item_id)?
            .ok_or_else(|| ElingError::InvalidInput(format!("memory item not found: {item_id}")))?;
        if existing.status == ItemStatus::Deleted {
            return Err(ElingError::InvalidInput(format!(
                "cannot edit deleted item: {item_id}"
            )));
        }
        if new_content.is_none() && new_type.is_none() && new_verification.is_none() {
            return Err(ElingError::InvalidInput(
                "edit requires at least one of content, item_type, or verification".to_string(),
            ));
        }

        let final_content = match new_content {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(ElingError::InvalidInput(
                        "memory item content cannot be empty".to_string(),
                    ));
                }
                trimmed.to_string()
            }
            None => existing.content.clone(),
        };
        if let Some(pattern) = detect_poisoning_pattern(&final_content) {
            return Err(ElingError::InvalidInput(format!(
                "memory item rejected by anti-poisoning guard (matched '{pattern}')"
            )));
        }

        let final_type = new_type.unwrap_or(existing.item_type);
        let final_verification = new_verification.unwrap_or(existing.verification_status);
        if requires_shared_verification(&existing.scope_uri, final_type)
            && !final_verification.is_verified()
        {
            return Err(ElingError::InvalidInput(format!(
                "{} in {} requires tool_verified or user_confirmed verification",
                final_type.as_str(),
                existing.scope_uri.as_str()
            )));
        }

        let content_changed = final_content != existing.content;
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE memory_items
             SET content = ?1,
                 item_type = ?2,
                 verification_status = ?3
             WHERE id = ?4",
            params![
                final_content,
                final_type.as_str(),
                final_verification.as_str(),
                item_id,
            ],
        )?;
        if content_changed {
            tx.execute(
                "DELETE FROM fts_memories WHERE record_id = ?1",
                params![item_id],
            )?;
            tx.execute(
                "INSERT INTO fts_memories (record_id, record_kind, scope_uri, content)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    item_id,
                    CandidateKind::CuratedItem.as_str(),
                    existing.scope_uri.as_str(),
                    final_content,
                ],
            )?;
            tx.execute(
                "DELETE FROM memory_vectors WHERE record_id = ?1",
                params![item_id],
            )?;
        }
        tx.commit()?;

        self.get_item(item_id)?
            .ok_or_else(|| ElingError::InvalidInput(format!("memory item not found: {item_id}")))
    }

    pub fn reject_item(&self, item_id: &str, purge: bool) -> Result<RejectOutcome> {
        let existing = self
            .get_item(item_id)?
            .ok_or_else(|| ElingError::InvalidInput(format!("memory item not found: {item_id}")))?;
        if purge {
            self.purge_items_by_ids(std::slice::from_ref(&existing.id))?;
            return Ok(RejectOutcome {
                item_id: existing.id,
                purged: true,
                status: ItemStatus::Deleted,
            });
        }

        let now = now_iso8601();
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE memory_items
             SET status = ?1, valid_to = COALESCE(valid_to, ?2)
             WHERE id = ?3",
            params![ItemStatus::Deleted.as_str(), now, item_id],
        )?;
        tx.execute(
            "DELETE FROM fts_memories WHERE record_id = ?1",
            params![item_id],
        )?;
        tx.execute(
            "DELETE FROM fts_chunks WHERE record_id = ?1",
            params![item_id],
        )?;
        tx.execute(
            "DELETE FROM memory_vectors WHERE record_id = ?1",
            params![item_id],
        )?;
        tx.execute(
            "DELETE FROM memory_chunk_vectors WHERE record_id = ?1",
            params![item_id],
        )?;
        tx.execute(
            "DELETE FROM memory_links WHERE source_id = ?1 OR target_id = ?1",
            params![item_id],
        )?;
        tx.execute(
            "DELETE FROM conversation_injections WHERE record_id = ?1",
            params![item_id],
        )?;
        tx.commit()?;

        Ok(RejectOutcome {
            item_id: existing.id,
            purged: false,
            status: ItemStatus::Deleted,
        })
    }

    pub fn resolve_conflict(
        &self,
        winner_id: &str,
        explicit_losers: &[String],
        merged_content: Option<&str>,
    ) -> Result<ConflictResolutionReport> {
        let winner = self.get_item(winner_id)?.ok_or_else(|| {
            ElingError::InvalidInput(format!("winner item not found: {winner_id}"))
        })?;
        if winner.status == ItemStatus::Deleted {
            return Err(ElingError::InvalidInput(format!(
                "cannot resolve conflict with deleted winner: {winner_id}"
            )));
        }

        let final_content = match merged_content {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(ElingError::InvalidInput(
                        "resolved content cannot be empty".to_string(),
                    ));
                }
                if let Some(pattern) = detect_poisoning_pattern(trimmed) {
                    return Err(ElingError::InvalidInput(format!(
                        "resolved content rejected by anti-poisoning guard (matched '{pattern}')"
                    )));
                }
                trimmed.to_string()
            }
            None => winner.content.clone(),
        };

        let mut loser_set: BTreeSet<String> = self
            .list_contradicting_item_ids(winner_id)?
            .into_iter()
            .collect();
        for id in explicit_losers {
            let trimmed = id.trim();
            if !trimmed.is_empty() && trimmed != winner_id {
                loser_set.insert(trimmed.to_string());
            }
        }
        loser_set.remove(winner_id);

        let now = now_iso8601();
        let next_conf = winner.confidence.max(0.95).clamp(0.0, 1.0);
        let content_changed = final_content != winner.content;
        let mut superseded_ids = Vec::new();

        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE memory_items
             SET content = ?1,
                 status = ?2,
                 valid_to = NULL,
                 verification_status = ?3,
                 confidence = ?4
             WHERE id = ?5",
            params![
                final_content,
                ItemStatus::Active.as_str(),
                VerificationStatus::UserConfirmed.as_str(),
                next_conf,
                winner_id,
            ],
        )?;
        if content_changed || winner.status != ItemStatus::Active {
            tx.execute(
                "DELETE FROM fts_memories WHERE record_id = ?1",
                params![winner_id],
            )?;
            tx.execute(
                "INSERT INTO fts_memories (record_id, record_kind, scope_uri, content)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    winner_id,
                    CandidateKind::CuratedItem.as_str(),
                    winner.scope_uri.as_str(),
                    final_content,
                ],
            )?;
        }
        if content_changed {
            tx.execute(
                "DELETE FROM memory_vectors WHERE record_id = ?1",
                params![winner_id],
            )?;
        }

        for loser_id in &loser_set {
            let updated = tx.execute(
                "UPDATE memory_items
                 SET status = ?1, valid_to = COALESCE(valid_to, ?2)
                 WHERE id = ?3 AND status != 'deleted'",
                params![ItemStatus::Superseded.as_str(), now, loser_id],
            )?;
            if updated > 0 {
                superseded_ids.push(loser_id.clone());
                let link_id = format!("lnk_{}", Uuid::new_v4().simple());
                tx.execute(
                    "INSERT INTO memory_links (id, source_id, target_id, relation, scope_uri, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        link_id,
                        winner_id,
                        loser_id,
                        RelationKind::Supersedes.as_str(),
                        winner.scope_uri.as_str(),
                        now,
                    ],
                )?;
            }
            tx.execute(
                "DELETE FROM memory_links
                 WHERE relation = 'contradicts'
                   AND ((source_id = ?1 AND target_id = ?2) OR (source_id = ?2 AND target_id = ?1))",
                params![winner_id, loser_id],
            )?;
        }
        tx.commit()?;

        let domain = trust_domain_key(&winner.scope_uri, winner.item_type);
        let _ = self.record_trust_outcome(&winner.author_id, &domain, true);

        let refreshed = self.get_item(winner_id)?.ok_or_else(|| {
            ElingError::InvalidInput(format!("winner item not found: {winner_id}"))
        })?;
        Ok(ConflictResolutionReport {
            winner: refreshed,
            superseded_ids,
        })
    }

    pub fn list_contradicting_item_ids(&self, item_id: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT CASE WHEN source_id = ?1 THEN target_id ELSE source_id END AS peer_id
             FROM memory_links
             WHERE relation = 'contradicts'
               AND (source_id = ?1 OR target_id = ?1)",
        )?;
        let rows = stmt.query_map(params![item_id], |r| r.get::<_, String>(0))?;
        let mut ids = Vec::new();
        for row in rows {
            let id = row?;
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        Ok(ids)
    }

    pub fn get_item_vectors_for_ids(
        &self,
        item_ids: &[String],
    ) -> Result<HashMap<String, Vec<f32>>> {
        let mut out = HashMap::new();
        if item_ids.is_empty() {
            return Ok(out);
        }
        let mut stmt = self.conn.prepare(
            "SELECT vector FROM memory_vectors
             WHERE record_id = ?1 AND record_kind = 'curated_item'",
        )?;
        for id in item_ids {
            let mut rows = stmt.query_map(params![id], |r| r.get::<_, Vec<u8>>(0))?;
            if let Some(row) = rows.next() {
                let blob = row?;
                let decoded = decode_f32_le_bytes(&blob);
                if !decoded.is_empty() {
                    out.insert(id.clone(), decoded);
                }
            }
        }
        Ok(out)
    }

    pub fn merge_item_sources_and_supersede(
        &self,
        keeper_id: &str,
        duplicate_id: &str,
        scope_uri: &ScopeUri,
    ) -> Result<bool> {
        let Some(keeper) = self.get_item(keeper_id)? else {
            return Ok(false);
        };
        let Some(duplicate) = self.get_item(duplicate_id)? else {
            return Ok(false);
        };
        if keeper.status != ItemStatus::Active || duplicate.status != ItemStatus::Active {
            return Ok(false);
        }

        let mut merged_sources: BTreeSet<String> = keeper.source_event_ids.into_iter().collect();
        merged_sources.extend(duplicate.source_event_ids);
        let merged_vec: Vec<String> = merged_sources.into_iter().collect();
        let sources_json = serde_json::to_string(&merged_vec)?;
        let now = now_iso8601();

        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE memory_items
             SET source_event_ids = ?1,
                 reinforcement_count = reinforcement_count + ?2
             WHERE id = ?3",
            params![
                sources_json,
                duplicate.reinforcement_count.max(0),
                keeper_id,
            ],
        )?;
        let updated = tx.execute(
            "UPDATE memory_items
             SET status = ?1, valid_to = COALESCE(valid_to, ?2)
             WHERE id = ?3 AND status = 'active'",
            params![ItemStatus::Superseded.as_str(), now, duplicate_id],
        )?;
        if updated > 0 {
            let link_id = format!("lnk_{}", Uuid::new_v4().simple());
            tx.execute(
                "INSERT INTO memory_links (id, source_id, target_id, relation, scope_uri, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    link_id,
                    keeper_id,
                    duplicate_id,
                    RelationKind::Supersedes.as_str(),
                    scope_uri.as_str(),
                    now,
                ],
            )?;
        }
        tx.commit()?;
        Ok(updated > 0)
    }
}
