use serde_json::Value;

use crate::core::domain::{RecallQuery, ScopeUri};
use crate::retrieval::{render_focused_context_blocks, ContextFocusConfig, HybridRetriever};

use super::McpServer;

impl<'a> McpServer<'a> {
    pub(super) fn parse_scope(&self, args: &Value) -> std::result::Result<ScopeUri, String> {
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

    pub(super) fn parse_read_scopes(
        &self,
        args: &Value,
    ) -> std::result::Result<Vec<ScopeUri>, String> {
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

    pub(super) fn parse_author_filter(args: &Value) -> Option<String> {
        args.get("author_id")
            .or_else(|| args.get("author"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
    }

    pub(super) fn tool_memory_search(&self, args: &Value) -> std::result::Result<String, String> {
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
        let mut focus_cfg = ContextFocusConfig::from_env();
        if args.get("full").and_then(Value::as_bool) == Some(true) {
            focus_cfg.enabled = false;
        }
        let rendered = render_focused_context_blocks(query_text, &result, true, focus_cfg);
        if rendered.is_empty() {
            Ok("No matching memories found.".to_string())
        } else {
            Ok(rendered)
        }
    }

    pub(super) fn tool_memory_timeline(&self, args: &Value) -> std::result::Result<String, String> {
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

    pub(super) fn tool_memory_grep(&self, args: &Value) -> std::result::Result<String, String> {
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
}
