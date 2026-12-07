use serde_json::{json, Value};

pub(crate) fn tool_definitions() -> Value {
    json!({
        "tools": [
            {
                "name": "memory_search",
                "description": "Search Eling centralized hybrid memory (FTS5 BM25 + EmbeddingGemma vectors + standing rules + temporal filtering) with Write-Single / Read-Merge space support.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Search query text" },
                        "scope_uri": { "type": "string", "description": "Optional Scope URI filter (e.g. space:personal/proj:* or space:acme/proj:eling)" },
                        "space": { "type": "string", "description": "Optional space name filter (e.g. personal, acme)" },
                        "read_scopes": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Optional list of Scope URIs or space names to Read-Merge"
                        },
                        "author_id": { "type": "string", "description": "Optional author filter (e.g. abdul)" },
                        "as_of": { "type": "string", "description": "Optional ISO-8601 timestamp for point-in-time recall" },
                        "limit": { "type": "integer", "description": "Maximum number of results (1-50)" },
                        "recent_turns": { "type": "integer", "description": "Optional number of recent raw turns to include (0-10)" }
                    },
                    "required": ["query"]
                }
            },
            {
                "name": "memory_timeline",
                "description": "Inspect chronological verbatim events from Eling's immutable L0 ledger within an optional space, author, and ISO-8601 time range.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "scope_uri": { "type": "string", "description": "Optional Scope URI filter" },
                        "space": { "type": "string", "description": "Optional space name filter" },
                        "read_scopes": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Optional list of Scope URIs or space names to merge"
                        },
                        "author_id": { "type": "string", "description": "Optional author filter" },
                        "since": { "type": "string", "description": "Optional ISO-8601 lower bound" },
                        "until": { "type": "string", "description": "Optional ISO-8601 upper bound" },
                        "limit": { "type": "integer", "description": "Maximum number of events (1-100)" }
                    }
                }
            },
            {
                "name": "memory_forget",
                "description": "Permanently scrub matching raw events, derived memory items, FTS5 entries, vectors, and graph links in the target scope.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Keyword or phrase to forget" },
                        "scope_uri": { "type": "string", "description": "Optional Scope URI filter" },
                        "space": { "type": "string", "description": "Optional space name filter" }
                    },
                    "required": ["query"]
                }
            },
            {
                "name": "memory_grep",
                "description": "Exact literal or wildcard (*) search over raw verbatim L0 events for error codes, file paths, and code symbols.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "pattern": { "type": "string", "description": "Exact substring or '*' glob pattern" },
                        "scope_uri": { "type": "string", "description": "Optional Scope URI filter" },
                        "space": { "type": "string", "description": "Optional space name filter" },
                        "read_scopes": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Optional list of Scope URIs or space names to search"
                        },
                        "case_sensitive": { "type": "boolean", "description": "Match exact character case (default false)" },
                        "limit": { "type": "integer", "description": "Maximum number of matches (1-50)" }
                    },
                    "required": ["pattern"]
                }
            },
            {
                "name": "memory_ingest",
                "description": "Append a verbatim raw event to Eling's immutable L0 ledger (zero-LLM write). Use to persist important conversation turns or facts from any MCP harness.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "text": { "type": "string", "description": "Verbatim event text to store" },
                        "scope_uri": { "type": "string", "description": "Optional Scope URI (defaults to server write scope)" },
                        "space": { "type": "string", "description": "Optional target space name" },
                        "author": { "type": "string", "description": "Author identifier (e.g. abdul, assistant, tool)" },
                        "author_id": { "type": "string", "description": "Alias for author identifier" },
                        "role": {
                            "type": "string",
                            "enum": ["user", "assistant", "tool", "tool_error", "system"],
                            "description": "Optional actor role (inferred if omitted)"
                        },
                        "session_id": { "type": "string", "description": "Optional session or conversation ID" },
                        "occurred_at": { "type": "string", "description": "Optional ISO-8601 timestamp" },
                        "verified": { "type": "boolean", "description": "Mark event as user_confirmed (default false)" }
                    },
                    "required": ["text"]
                }
            },
            {
                "name": "memory_remember",
                "description": "Store an active user-confirmed standing rule, preference, or semantic fact with automatic supersede linking and AGENTS.md sync.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "content": { "type": "string", "description": "Concise standalone rule, preference, or fact" },
                        "item_type": {
                            "type": "string",
                            "enum": ["standing_rule", "preference", "semantic_fact"],
                            "description": "Item category (default standing_rule)"
                        },
                        "scope_uri": { "type": "string", "description": "Optional Scope URI" },
                        "space": { "type": "string", "description": "Optional target space name" },
                        "author_id": { "type": "string", "description": "Optional author identifier" },
                        "session_id": { "type": "string", "description": "Optional session or conversation ID" }
                    },
                    "required": ["content"]
                }
            },
            {
                "name": "memory_sleep",
                "description": "Run one-shot off-path sleep consolidation (date anchoring, failure clustering, note folding, decay, vector backfill, and AGENTS.md sync).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "scope_uri": { "type": "string", "description": "Optional default Scope URI for consolidation" },
                        "space": { "type": "string", "description": "Optional target space name" },
                        "batch_limit": { "type": "integer", "description": "Maximum unconsolidated events to process (1-500, default 100)" },
                        "reembed": { "type": "boolean", "description": "Clear existing vectors and backfill all records with the active embedding model/dims (default false)" }
                    }
                }
            }
        ]
    })
}
