use serde_json::Value;
use std::path::Path;

use crate::core::domain::{ActorRole, ItemType, NewEvent, VerificationStatus};
use crate::core::fast_path::{store_remembered_item, sync_standing_rules_file, RememberRequest};
use crate::hooks::system_pid_alive;
use crate::http::decision::DecisionConfig;
use crate::http::llm::LlmConfig;
use crate::sleep::{ConsolidatorConfig, SleepConsolidator};

use super::McpServer;

impl<'a> McpServer<'a> {
    pub(super) fn tool_memory_forget(&self, args: &Value) -> std::result::Result<String, String> {
        let query_text = args
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if query_text.is_empty() {
            return Err("query parameter is required".to_string());
        }
        let scope = self.parse_scope(args)?;
        let report = self
            .store
            .forget_matching(query_text, &scope)
            .map_err(|e| e.to_string())?;
        if let Some(rules_path) = self.rules_md_path {
            if let Err(err) = sync_standing_rules_file(self.store, None, rules_path) {
                eprintln!("eling warning: failed to sync standing rules after forget: {err}");
            }
        }
        Ok(format!(
            "Scrubbed memories matching '{}': deleted_events={}, deleted_items={}, repaired_items={}, deleted_vectors={}, deleted_links={}",
            query_text,
            report.deleted_events,
            report.deleted_items,
            report.repaired_items,
            report.deleted_vectors,
            report.deleted_links
        ))
    }

    pub(super) fn tool_memory_ingest(&self, args: &Value) -> std::result::Result<String, String> {
        let text = args
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if text.is_empty() {
            return Err("text parameter is required".to_string());
        }
        let scope = self.parse_scope(args)?;
        let author = args
            .get("author_id")
            .or_else(|| args.get("author"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| self.default_author.clone());
        let actor_role = match args.get("role").and_then(Value::as_str) {
            Some(raw) if !raw.trim().is_empty() => ActorRole::parse(raw),
            _ => ActorRole::from_legacy_author(&author),
        };
        let session_id = args
            .get("session_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("mcp-session")
            .to_string();
        let occurred_at = args
            .get("occurred_at")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let verified = args
            .get("verified")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let verification_status = if verified {
            VerificationStatus::UserConfirmed
        } else {
            VerificationStatus::Unverified
        };

        let event = self
            .store
            .append_event(NewEvent {
                session_id,
                scope_uri: scope,
                author_id: author,
                actor_role,
                content_raw: text.to_string(),
                occurred_at,
                verification_status,
                idempotency_key: None,
            })
            .map_err(|e| e.to_string())?;
        serde_json::to_string(&event).map_err(|e| e.to_string())
    }

    pub(super) fn tool_memory_remember(&self, args: &Value) -> std::result::Result<String, String> {
        let content = args
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if content.is_empty() {
            return Err("content parameter is required".to_string());
        }
        let item_type_raw = args
            .get("item_type")
            .and_then(Value::as_str)
            .unwrap_or("standing_rule")
            .trim();
        let item_type = match item_type_raw {
            "standing_rule" => ItemType::StandingRule,
            "preference" => ItemType::Preference,
            "semantic_fact" => ItemType::SemanticFact,
            other => {
                return Err(format!(
                    "unsupported item_type '{other}': expected standing_rule, preference, or semantic_fact"
                ));
            }
        };
        let scope = self.parse_scope(args)?;
        let author_id =
            Self::parse_author_filter(args).unwrap_or_else(|| self.default_author.clone());
        let session_id = args
            .get("session_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("mcp-session");

        let outcome = store_remembered_item(
            self.store,
            RememberRequest {
                scope_uri: &scope,
                session_id,
                author_id: &author_id,
                raw_content: content,
                item_content: content.to_string(),
                item_type,
            },
            self.rules_md_path,
        )
        .map_err(|e| e.to_string())?;

        if outcome.kept_existing {
            return Ok(format!(
                "Kept higher-ranked existing {} [id={}]: {}",
                outcome.item.item_type.as_str(),
                outcome.item.id,
                outcome.item.content
            ));
        }
        if let Some(conflict_id) = outcome.contested_with_id {
            return Ok(format!(
                "Stored CONTESTED {} [id={}, conflicts_with={}]: {}",
                outcome.item.item_type.as_str(),
                outcome.item.id,
                conflict_id,
                outcome.item.content
            ));
        }
        match outcome.superseded_id {
            Some(old_id) => Ok(format!(
                "Stored {} [id={}, supersedes={}]: {}",
                outcome.item.item_type.as_str(),
                outcome.item.id,
                old_id,
                outcome.item.content
            )),
            None => Ok(format!(
                "Stored {} [id={}]: {}",
                outcome.item.item_type.as_str(),
                outcome.item.id,
                outcome.item.content
            )),
        }
    }

    pub(super) fn tool_memory_sleep(&self, args: &Value) -> std::result::Result<String, String> {
        let scope = self.parse_scope(args)?;
        let batch_limit = args
            .get("batch_limit")
            .and_then(Value::as_u64)
            .map(|n| (n as usize).clamp(1, 500))
            .unwrap_or(100);
        let reembed = args
            .get("reembed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let semantic_dedup = args.get("semantic_dedup").and_then(Value::as_bool);
        let llm_fold = args.get("llm_fold").and_then(Value::as_bool);

        let llm = LlmConfig::from_env().build();
        let decision = DecisionConfig::from_env().build();
        let mut config = ConsolidatorConfig::new(scope, self.rules_md_path.map(Path::to_path_buf));
        config.batch_limit = batch_limit;
        config.reembed = reembed;
        if let Some(enabled) = semantic_dedup {
            config.semantic_dedup = enabled;
        }
        if let Some(enabled) = llm_fold {
            config.llm_fold = enabled;
        }

        let consolidator = SleepConsolidator::new(self.store, llm.as_ref(), self.embedder, config)
            .with_decision_client(decision.as_ref());
        let report = consolidator
            .run_once(std::process::id(), system_pid_alive)
            .map_err(|e| e.to_string())?;
        serde_json::to_string(&report).map_err(|e| e.to_string())
    }
}
