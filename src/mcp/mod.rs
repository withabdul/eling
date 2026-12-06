mod tools;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::Path;

use crate::core::domain::{RecallQuery, ScopeUri};
use crate::core::error::Result;
use crate::core::fast_path::sync_standing_rules_file;
use crate::http::embedder::Embedder;
use crate::retrieval::{render_context_blocks, HybridRetriever};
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
    rules_md_path: Option<&'a Path>,
}

impl<'a> McpServer<'a> {
    pub fn new(
        store: &'a MemoryStore,
        embedder: &'a dyn Embedder,
        default_scope: ScopeUri,
        rules_md_path: Option<&'a Path>,
    ) -> Self {
        Self {
            store,
            embedder,
            default_scope,
            rules_md_path,
        }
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
        match args.get("scope_uri").and_then(Value::as_str) {
            Some(raw) if !raw.trim().is_empty() => ScopeUri::parse(raw).map_err(|e| e.to_string()),
            _ => Ok(self.default_scope.clone()),
        }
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
        let scope = self.parse_scope(args)?;
        let mut query = RecallQuery::new(query_text, scope);
        if let Some(as_of) = args.get("as_of").and_then(Value::as_str) {
            query.as_of = Some(as_of.to_string());
        }
        if let Some(limit) = args.get("limit").and_then(Value::as_u64) {
            query.limit = (limit as usize).clamp(1, 50);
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
        let scope = self.parse_scope(args)?;
        let since = args.get("since").and_then(Value::as_str);
        let until = args.get("until").and_then(Value::as_str);
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .map(|n| (n as usize).clamp(1, 100))
            .unwrap_or(20);
        let events = self
            .store
            .timeline(&scope, since, until, limit)
            .map_err(|e| e.to_string())?;
        if events.is_empty() {
            return Ok("No timeline events found.".to_string());
        }
        let mut out = String::from("[MEMORY TIMELINE]\n");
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
        let scope = self.parse_scope(args)?;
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
            .grep_literal(pattern, &scope, case_sensitive, limit)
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
