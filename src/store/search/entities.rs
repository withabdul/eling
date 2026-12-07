use rusqlite::{params, params_from_iter, types::Value as SqlValue};
use std::collections::{HashMap, HashSet};

use crate::core::domain::{CandidateKind, ScopeUri};
use crate::core::error::Result;
use crate::store::{build_scopes_clause, MemoryStore};

use super::query::is_retrieval_stopword;

impl MemoryStore {
    pub fn search_by_entities(
        &self,
        query: &str,
        scope_uri: &ScopeUri,
        limit: usize,
    ) -> Result<Vec<(String, CandidateKind, f64)>> {
        self.search_by_entities_multi(query, std::slice::from_ref(scope_uri), limit)
    }

    pub fn search_by_entities_multi(
        &self,
        query: &str,
        scopes: &[ScopeUri],
        limit: usize,
    ) -> Result<Vec<(String, CandidateKind, f64)>> {
        if scopes.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let query_tokens: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-' && c != '/')
            .map(str::to_lowercase)
            .filter(|t| t.len() >= 3 && !is_retrieval_stopword(t))
            .collect();
        if query_tokens.is_empty() {
            return Ok(Vec::new());
        }

        let (ent_scope_clause, ent_scope_vals) = build_scopes_clause(scopes, 1);
        let mut matched_entities: Vec<String> = Vec::new();
        {
            let sql = format!(
                "SELECT id, name FROM memory_entities
                 WHERE {ent_scope_clause}"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(ent_scope_vals.iter()), |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (ent_id, name) = row?;
                let lower = name.to_lowercase();
                let hit = query_tokens.iter().any(|tok| {
                    lower == *tok
                        || (tok.len() >= 4 && (lower.contains(tok) || tok.contains(&lower)))
                });
                if hit {
                    matched_entities.push(ent_id);
                }
            }
        }
        if matched_entities.is_empty() {
            return Ok(Vec::new());
        }

        let (link_scope_clause, link_scope_vals) = build_scopes_clause(scopes, 2);
        let link_sql = format!(
            "SELECT source_id FROM memory_links
             WHERE target_id = ?1
               AND relation = 'mentions'
               AND {link_scope_clause}"
        );

        let mut item_scores: HashMap<String, f64> = HashMap::new();
        let mut one_hop_items: Vec<String> = Vec::new();
        {
            let mut stmt = self.conn.prepare(&link_sql)?;
            for ent_id in &matched_entities {
                let mut bind = Vec::with_capacity(1 + link_scope_vals.len());
                bind.push(SqlValue::Text(ent_id.clone()));
                bind.extend(link_scope_vals.iter().cloned());
                let rows =
                    stmt.query_map(params_from_iter(bind.iter()), |row| row.get::<_, String>(0))?;
                for row in rows {
                    let item_id = row?;
                    if !item_scores.contains_key(&item_id) {
                        one_hop_items.push(item_id.clone());
                    }
                    *item_scores.entry(item_id).or_insert(0.0) += 1.0;
                }
            }
        }

        let matched_set: HashSet<String> = matched_entities.into_iter().collect();
        let mut bridge_entities: HashSet<String> = HashSet::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT target_id FROM memory_links
                 WHERE source_id = ?1 AND relation = 'mentions'",
            )?;
            for item_id in one_hop_items.iter().take(12) {
                let rows = stmt.query_map(params![item_id], |row| row.get::<_, String>(0))?;
                for row in rows {
                    let target = row?;
                    if !matched_set.contains(&target) {
                        bridge_entities.insert(target);
                    }
                }
            }
        }

        if !bridge_entities.is_empty() {
            let mut stmt = self.conn.prepare(&link_sql)?;
            for ent_id in bridge_entities.into_iter().take(16) {
                let mut bind = Vec::with_capacity(1 + link_scope_vals.len());
                bind.push(SqlValue::Text(ent_id));
                bind.extend(link_scope_vals.iter().cloned());
                let rows =
                    stmt.query_map(params_from_iter(bind.iter()), |row| row.get::<_, String>(0))?;
                for row in rows {
                    let item_id = row?;
                    *item_scores.entry(item_id).or_insert(0.0) += 0.45;
                }
            }
        }

        let mut ranked: Vec<(String, CandidateKind, f64)> = item_scores
            .into_iter()
            .map(|(id, score)| (id, CandidateKind::CuratedItem, score))
            .collect();
        ranked.sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        ranked.truncate(limit);
        Ok(ranked)
    }
}
