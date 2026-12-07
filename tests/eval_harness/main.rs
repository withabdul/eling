#[path = "../common/mod.rs"]
mod common;

mod rules;
mod suite;
mod temporal;

use common::KeywordEmbedder;

pub(crate) const EVAL_EMBEDDER: KeywordEmbedder = KeywordEmbedder::new(
    "eval-embeddinggemma-2",
    [
        &["secret", "omega", "token"],
        &["database", "postgres", "cockroach"],
        &["theme", "dark", "light"],
        &["deploy", "region", "singapore"],
    ],
);
