mod review;
mod tools;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::Path;

use crate::core::domain::{
    ActorRole, ItemType, NewEvent, RecallQuery, ScopeUri, VerificationStatus,
};
use crate::core::error::Result;
use crate::core::fast_path::{store_remembered_item, sync_standing_rules_file, RememberRequest};
use crate::hooks::system_pid_alive;
use crate::http::decision::DecisionConfig;
use crate::http::embedder::Embedder;
use crate::http::llm::LlmConfig;
use crate::retrieval::{render_context_blocks, HybridRetriever};
use crate::sleep::{ConsolidatorConfig, SleepConsolidator};
use crate::store::MemoryStore;

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    jsonrpc: Option<String>,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<JsonRpcError>,
}

#[derive(Debug, Serialize)]
struct JsonRpcError {
    code: i64,
    message: String,
}

pub struct McpServer<'a> {
    store: &'a MemoryStore,
    embedder: &'a dyn Embedder,
    default_scope: ScopeUri,
    default_read_scopes: Vec<ScopeUri>,
    default_author: String,
    rules_md_path: Option<&'a Path>,
}

impl<'a> McpServer<'a> {
    pub fn new(
        store: &'a MemoryStore,
        embedder: &'a dyn Embedder,
        default_scope: ScopeUri,
        rules_md_path: Option<&'a Path>,
    ) -> Self {
        let default_read_scopes = vec![default_scope.clone()];
        Self {
            store,
            embedder,
            default_scope,
            default_read_scopes,
            default_author: "me".to_string(),
            rules_md_path,
        }
    }

    pub fn with_author(mut self, author: impl Into<String>) -> Self {
        let raw = author.into();
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            self.default_author = trimmed.to_string();
        }
        self
    }

    pub fn with_read_scopes(mut self, scopes: Vec<ScopeUri>) -> Self {
        if !scopes.is_empty() {
            self.default_read_scopes = scopes;
        }
        self
    }

    pub fn serve_stdio<R: BufRead, W: Write>(&self, reader: R, mut writer: W) -> Result<()> {
        for line in reader.lines() {
            let raw = line?;
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(response) = self.handle_line(trimmed) {
                let encoded = serde_json::to_string(&response)?;
                writeln!(writer, "{encoded}")?;
                writer.flush()?;
            }
        }
        Ok(())
    }

    pub fn handle_line(&self, raw_json: &str) -> Option<Value> {
        let req: JsonRpcRequest = match serde_json::from_str(raw_json) {
            Ok(r) => r,
            Err(e) => {
                return Some(error_response(
                    Value::Null,
                    -32700,
                    format!("parse error: {e}"),
                ));
            }
        };

        if let Some(ref version) = req.jsonrpc {
            if version != "2.0" {
                return Some(error_response(
                    req.id.unwrap_or(Value::Null),
                    -32600,
                    format!("unsupported jsonrpc version: {version}"),
                ));
            }
        }

        let id = req.id?;

        let response = match req.method.as_str() {
            "initialize" => JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: Some(json!({
                    "protocolVersion": "2025-03-26",
                    "capabilities": {
                        "tools": {}
                    },
                    "serverInfo": {
                        "name": "eling",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                })),
                error: None,
            },
            "ping" => JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: Some(json!({})),
                error: None,
            },
            "tools/list" => JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: Some(tools::tool_definitions()),
                error: None,
            },
            "tools/call" => self.handle_tool_call(id, &req.params),
            _ => JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: None,
                error: Some(JsonRpcError {
                    code: -32601,
                    message: format!("method not found: {}", req.method),
                }),
            },
        };

        serde_json::to_value(response).ok()
    }

    fn handle_tool_call(&self, id: Value, params: &Value) -> JsonRpcResponse {
        let name = params.get("name").and_then(Value::as_str).unwrap_or("");
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        let outcome = match name {
            "memory_search" => self.tool_memory_search(&args),
            "memory_timeline" => self.tool_memory_timeline(&args),
            "memory_forget" => self.tool_memory_forget(&args),
            "memory_grep" => self.tool_memory_grep(&args),
            "memory_ingest" => self.tool_memory_ingest(&args),
            "memory_remember" => self.tool_memory_remember(&args),
            "memory_sleep" => self.tool_memory_sleep(&args),
            "memory_review" => self.tool_memory_review(&args),
            _ => Err(format!("unknown tool: {name}")),
        };

        match outcome {
            Ok(text) => JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: Some(json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": false
                })),
                error: None,
            },
            Err(err_msg) => JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: Some(json!({
                    "content": [{ "type": "text", "text": err_msg }],
                    "isError": true
                })),
                error: None,
            },
        }
    }

    fn parse_scope(&self, args: &Value) -> std::result::Result<ScopeUri, String> {
        if let Some(raw) = args
            .get("scope_uri")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return ScopeUri::parse(raw).map_err(|e| e.to_string());
        }
        if let Some(space) = args
            .get("space")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let project = self.default_scope.project_name();
            return match project {
                Some(proj) if proj != "*" => Ok(ScopeUri::for_space(space, proj)),
                _ => Ok(ScopeUri::space_wildcard(space)),
            };
        }
        Ok(self.default_scope.clone())
    }

    fn parse_read_scopes(&self, args: &Value) -> std::result::Result<Vec<ScopeUri>, String> {
        if let Some(arr) = args.get("read_scopes").and_then(Value::as_array) {
            let mut parsed = Vec::new();
            for entry in arr {
                let Some(raw) = entry.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                    continue;
                };
                let scope = if raw.contains(':') {
                    ScopeUri::parse(raw).map_err(|e| e.to_string())?
                } else {
                    match self.default_scope.project_name() {
                        Some(proj) if proj != "*" => ScopeUri::for_space(raw, proj),
                        _ => ScopeUri::space_wildcard(raw),
                    }
                };
                if !parsed.contains(&scope) {
                    parsed.push(scope);
                }
            }
            if !parsed.is_empty() {
                return Ok(parsed);
            }
        }
        let has_explicit = args
            .get("scope_uri")
            .or_else(|| args.get("space"))
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        if has_explicit {
            return Ok(vec![self.parse_scope(args)?]);
        }
        Ok(self.default_read_scopes.clone())
    }

    fn parse_author_filter(args: &Value) -> Option<String> {
        args.get("author_id")
            .or_else(|| args.get("author"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
    }

    fn tool_memory_search(&self, args: &Value) -> std::result::Result<String, String> {
        let query_text = args
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if query_text.is_empty() {
            return Err("query parameter is required".to_string());
        }
        let read_scopes = self.parse_read_scopes(args)?;
        let primary_scope = read_scopes
            .first()
            .cloned()
            .unwrap_or_else(|| self.default_scope.clone());
        let mut query = RecallQuery::new(query_text, primary_scope);
        query.read_scopes = read_scopes;
        query.author_filter = Self::parse_author_filter(args);
        if let Some(as_of) = args.get("as_of").and_then(Value::as_str) {
            query.as_of = Some(as_of.to_string());
        }
        if let Some(limit) = args.get("limit").and_then(Value::as_u64) {
            let clamped = (limit as usize).clamp(1, 50);
            query.limit = clamped;
            query.raw_slot_limit = clamped.div_ceil(2);
        }
        if let Some(recent) = args.get("recent_turns").and_then(Value::as_u64) {
            query.recent_turns_limit = (recent as usize).min(10);
        }
        let retriever = HybridRetriever::new(self.store, self.embedder);
        let result = retriever.recall(&query).map_err(|e| e.to_string())?;
        let rendered = render_context_blocks(&result, true);
        if rendered.is_empty() {
            Ok("No matching memories found.".to_string())
        } else {
            Ok(rendered)
        }
    }

    fn tool_memory_timeline(&self, args: &Value) -> std::result::Result<String, String> {
        let read_scopes = self.parse_read_scopes(args)?;
        let author_filter = Self::parse_author_filter(args);
        let since = args.get("since").and_then(Value::as_str);
        let until = args.get("until").and_then(Value::as_str);
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .map(|n| (n as usize).clamp(1, 100))
            .unwrap_or(20);
        let events = self
            .store
            .timeline_multi(&read_scopes, author_filter.as_deref(), since, until, limit)
            .map_err(|e| e.to_string())?;
        if events.is_empty() {
            return Ok("No timeline events found.".to_string());
        }
        let mut out = String::from("[MEMORY TIMELINE]\n");
        for e in events {
            out.push_str(&format!(
                "- [{} | {} | {} | {} | {}] {}\n",
                e.occurred_at,
                e.id,
                e.author_id,
                e.scope_uri.as_str(),
                e.verification_status.as_str(),
                e.content_raw.replace('\n', " ")
            ));
        }
        Ok(out)
    }

    fn tool_memory_forget(&self, args: &Value) -> std::result::Result<String, String> {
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

    fn tool_memory_grep(&self, args: &Value) -> std::result::Result<String, String> {
        let pattern = args
            .get("pattern")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if pattern.is_empty() {
            return Err("pattern parameter is required".to_string());
        }
        let read_scopes = self.parse_read_scopes(args)?;
        let case_sensitive = args
            .get("case_sensitive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .map(|n| (n as usize).clamp(1, 50))
            .unwrap_or(20);
        let events = self
            .store
            .grep_literal_multi(pattern, &read_scopes, case_sensitive, limit)
            .map_err(|e| e.to_string())?;
        if events.is_empty() {
            return Ok("No literal memory matches found.".to_string());
        }
        let mut out = String::from("[MEMORY GREP MATCHES]\n");
        for e in events {
            out.push_str(&format!(
                "- [{} | {} | {} | {}] {}\n",
                e.occurred_at,
                e.id,
                e.author_id,
                e.verification_status.as_str(),
                e.content_raw.replace('\n', " ")
            ));
        }
        Ok(out)
    }

    fn tool_memory_ingest(&self, args: &Value) -> std::result::Result<String, String> {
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

    fn tool_memory_remember(&self, args: &Value) -> std::result::Result<String, String> {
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

    fn tool_memory_sleep(&self, args: &Value) -> std::result::Result<String, String> {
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

fn error_response(id: Value, code: i64, message: String) -> Value {
    serde_json::to_value(JsonRpcResponse {
        jsonrpc: "2.0",
        id,
        result: None,
        error: Some(JsonRpcError { code, message }),
    })
    .unwrap_or(Value::Null)
}
