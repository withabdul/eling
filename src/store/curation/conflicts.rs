use rusqlite::params;
use std::collections::{BTreeSet, HashMap};
use uuid::Uuid;

use crate::core::domain::{
    now_iso8601, CandidateKind, ItemStatus, RelationKind, ScopeUri, VerificationStatus,
};
use crate::core::error::{ElingError, Result};
use crate::core::governance::{detect_poisoning_pattern, trust_domain_key};
use crate::store::search::decode_f32_le_bytes;
use crate::store::MemoryStore;

use super::types::ConflictResolutionReport;

impl MemoryStore {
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
