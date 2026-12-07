#[path = "../common/mod.rs"]
mod common;

mod hooks_mcp;
mod retrieval;
mod sleep;
mod store;

use common::KeywordEmbedder;

pub(crate) const FAKE_EMBEDDER: KeywordEmbedder = KeywordEmbedder::new(
    "fake-embeddinggemma-2",
    [
        &["database", "sqlite", "postgres"],
        &["auth", "oauth", "jwt"],
        &["deploy", "docker", "ci"],
        &["rust", "cargo", "clippy"],
    ],
);
