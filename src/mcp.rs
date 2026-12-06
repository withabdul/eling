use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::Path;

use crate::domain::{RecallQuery, ScopeUri};
use crate::embedder::Embedder;
use crate::error::Result;
use crate::fast_path::sync_standing_rules_file;
use crate::retrieval::{render_context_blocks, HybridRetriever};
use crate::store::MemoryStore;

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    #[allow(dead_code)]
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
                return Some(
                    serde_json::to_value(JsonRpcResponse {
                        jsonrpc: "2.0",
                        id: Value::Null,
                        result: None,
                        error: Some(JsonRpcError {
                            code: -32700,
                            message: format!("parse error: {e}"),
                        }),
                    })
                    .unwrap_or(Value::Null),
                );
            }
        };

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
                result: Some(tool_definitions()),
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
        let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));

        let outcome = match name {
            "memory_search" => self.tool_memory_search(&args),
            "memory_timeline" => self.tool_memory_timeline(&args),
            "memory_forget" => self.tool_memory_forget(&args),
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
            Some(raw) if !raw.trim().is_empty() => {
                ScopeUri::parse(raw).map_err(|e| e.to_string())
            }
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
            let _ = sync_standing_rules_file(self.store, &scope, rules_path);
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
}

fn tool_definitions() -> Value {
    json!({
        "tools": [
            {
                "name": "memory_search",
                "description": "Search Eling local hybrid memory (FTS5 BM25 + EmbeddingGemma vectors + standing rules + temporal filtering). Use for deep or explicit lookups beyond automatic hook recall.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Search query text" },
                        "scope_uri": { "type": "string", "description": "Optional Scope URI filter (e.g. user:me/proj:*)" },
                        "as_of": { "type": "string", "description": "Optional ISO-8601 timestamp for point-in-time recall" },
                        "limit": { "type": "integer", "description": "Maximum number of results (1-50)" }
                    },
                    "required": ["query"]
                }
            },
            {
                "name": "memory_timeline",
                "description": "Inspect chronological verbatim events from Eling's immutable L0 ledger within an optional ISO-8601 time range.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "scope_uri": { "type": "string", "description": "Optional Scope URI filter" },
                        "since": { "type": "string", "description": "Optional ISO-8601 lower bound" },
                        "until": { "type": "string", "description": "Optional ISO-8601 upper bound" },
                        "limit": { "type": "integer", "description": "Maximum number of events (1-100)" }
                    }
                }
            },
            {
                "name": "memory_forget",
                "description": "Permanently scrub matching raw events, derived memory items, FTS5 entries, vectors, and graph links.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Keyword or phrase to forget" },
                        "scope_uri": { "type": "string", "description": "Optional Scope URI filter" }
                    },
                    "required": ["query"]
                }
            }
        ]
    })
}
