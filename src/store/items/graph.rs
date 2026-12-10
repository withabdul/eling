use rusqlite::{params, OptionalExtension};
use uuid::Uuid;

use crate::core::domain::{
    now_iso8601, CandidateKind, Entity, ItemStatus, MemoryItem, MemoryLink, NewMemoryItem,
    RelationKind, ScopeUri,
};
use crate::core::error::{ElingError, Result};
use crate::core::governance::{
    detect_poisoning_pattern, requires_shared_verification, trust_domain_key,
};
use crate::store::{parse_scope_column, MemoryStore};

impl MemoryStore {
    pub fn insert_item(&self, mut input: NewMemoryItem) -> Result<MemoryItem> {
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

        input.content = self.redaction.redact(&input.content).text;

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
}
