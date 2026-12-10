use rusqlite::params;

use crate::core::domain::{
    now_iso8601, CandidateKind, ItemStatus, ItemType, MemoryItem, VerificationStatus,
};
use crate::core::error::{ElingError, Result};
use crate::core::governance::{
    detect_poisoning_pattern, requires_shared_verification, trust_domain_key,
};
use crate::store::MemoryStore;

use super::types::RejectOutcome;

impl MemoryStore {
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
}
