mod mutate;
mod protocol;
mod query;
mod review;
mod tools;

use std::path::Path;

use crate::core::domain::ScopeUri;
use crate::http::embedder::Embedder;
use crate::store::MemoryStore;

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
}
