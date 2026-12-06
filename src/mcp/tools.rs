use serde_json::{json, Value};

pub(crate) fn tool_definitions() -> Value {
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
                        "limit": { "type": "integer", "description": "Maximum number of results (1-50)" },
                        "recent_turns": { "type": "integer", "description": "Optional number of recent raw turns to include (0-10)" }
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
            },
            {
                "name": "memory_grep",
                "description": "Exact literal or wildcard (*) search over raw verbatim L0 events for error codes, file paths, and code symbols.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "pattern": { "type": "string", "description": "Exact substring or '*' glob pattern" },
                        "scope_uri": { "type": "string", "description": "Optional Scope URI filter" },
                        "case_sensitive": { "type": "boolean", "description": "Match exact character case (default false)" },
                        "limit": { "type": "integer", "description": "Maximum number of matches (1-50)" }
                    },
                    "required": ["pattern"]
                }
            }
        ]
    })
}
