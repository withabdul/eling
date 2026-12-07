use serde_json::Value;

use crate::core::domain::{ItemType, VerificationStatus};
use crate::core::fast_path::sync_standing_rules_file;
use crate::store::{ReviewFilter, ReviewListMode};

use super::McpServer;

impl<'a> McpServer<'a> {
    pub(super) fn tool_memory_review(&self, args: &Value) -> std::result::Result<String, String> {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("list")
            .trim()
            .to_ascii_lowercase();

        match action.as_str() {
            "list" => self.review_list(args),
            "inspect" => self.review_inspect(args),
            "approve" => self.review_approve(args),
            "edit" => self.review_edit(args),
            "reject" => self.review_reject(args),
            "resolve" => self.review_resolve(args),
            other => Err(format!(
                "unsupported review action '{other}': expected list, inspect, approve, edit, reject, or resolve"
            )),
        }
    }

    fn review_list(&self, args: &Value) -> std::result::Result<String, String> {
        let read_scopes = self.parse_read_scopes(args)?;
        let mode = match args.get("status").and_then(Value::as_str) {
            Some(raw) if !raw.trim().is_empty() => ReviewListMode::parse(raw).ok_or_else(|| {
                format!(
                    "unsupported status '{raw}': expected review, unverified, contested, active, or all"
                )
            })?,
            _ => ReviewListMode::Review,
        };
        let item_type = parse_optional_item_type(args)?;
        let author_id = Self::parse_author_filter(args);
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .map(|n| (n as usize).clamp(1, 100))
            .unwrap_or(25);

        let items = self
            .store
            .list_review_items_multi(
                &read_scopes,
                &ReviewFilter {
                    mode,
                    item_type,
                    author_id,
                },
                limit,
            )
            .map_err(|e| e.to_string())?;
        serde_json::to_string_pretty(&items).map_err(|e| e.to_string())
    }

    fn review_inspect(&self, args: &Value) -> std::result::Result<String, String> {
        let item_id = require_non_empty_str(args, "item_id")?;
        let inspection = self
            .store
            .inspect_item(item_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("memory item not found: {item_id}"))?;
        serde_json::to_string_pretty(&inspection).map_err(|e| e.to_string())
    }

    fn review_approve(&self, args: &Value) -> std::result::Result<String, String> {
        let item_id = require_non_empty_str(args, "item_id")?;
        let new_content = optional_non_empty_str(args, "content");
        let new_type = parse_optional_item_type(args)?;
        let updated = self
            .store
            .approve_item(item_id, new_content, new_type)
            .map_err(|e| e.to_string())?;
        self.sync_rules_after_curation();
        serde_json::to_string_pretty(&updated).map_err(|e| e.to_string())
    }

    fn review_edit(&self, args: &Value) -> std::result::Result<String, String> {
        let item_id = require_non_empty_str(args, "item_id")?;
        let new_content = optional_non_empty_str(args, "content");
        let new_type = parse_optional_item_type(args)?;
        let verification = args.get("verified").and_then(Value::as_bool).map(|v| {
            if v {
                VerificationStatus::UserConfirmed
            } else {
                VerificationStatus::Unverified
            }
        });
        let updated = self
            .store
            .edit_item(item_id, new_content, new_type, verification)
            .map_err(|e| e.to_string())?;
        self.sync_rules_after_curation();
        serde_json::to_string_pretty(&updated).map_err(|e| e.to_string())
    }

    fn review_reject(&self, args: &Value) -> std::result::Result<String, String> {
        let item_id = require_non_empty_str(args, "item_id")?;
        let purge = args.get("purge").and_then(Value::as_bool).unwrap_or(false);
        let outcome = self
            .store
            .reject_item(item_id, purge)
            .map_err(|e| e.to_string())?;
        self.sync_rules_after_curation();
        serde_json::to_string_pretty(&outcome).map_err(|e| e.to_string())
    }

    fn review_resolve(&self, args: &Value) -> std::result::Result<String, String> {
        let winner_id = args
            .get("winner_id")
            .or_else(|| args.get("item_id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "winner_id parameter is required for resolve".to_string())?;
        let loser_ids: Vec<String> = args
            .get("loser_ids")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let merged_content = optional_non_empty_str(args, "content");
        let report = self
            .store
            .resolve_conflict(winner_id, &loser_ids, merged_content)
            .map_err(|e| e.to_string())?;
        self.sync_rules_after_curation();
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())
    }

    fn sync_rules_after_curation(&self) {
        if let Some(rules_path) = self.rules_md_path {
            if let Err(err) = sync_standing_rules_file(self.store, None, rules_path) {
                eprintln!("eling warning: failed to sync standing rules after curation: {err}");
            }
        }
    }
}

fn require_non_empty_str<'a>(args: &'a Value, key: &str) -> std::result::Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{key} parameter is required"))
}

fn optional_non_empty_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn parse_optional_item_type(args: &Value) -> std::result::Result<Option<ItemType>, String> {
    match args.get("item_type").and_then(Value::as_str) {
        Some(raw) if !raw.trim().is_empty() => ItemType::parse(raw.trim())
            .map(Some)
            .ok_or_else(|| format!("unsupported item_type '{raw}'")),
        _ => Ok(None),
    }
}
