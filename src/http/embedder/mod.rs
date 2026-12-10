mod config;
mod formatting;
mod providers;

use crate::core::error::Result;

#[cfg(test)]
pub(crate) use config::resolve_sleep_embed_timeout_ms;
pub use config::EmbedderConfig;
pub use formatting::{
    format_embedding_gemma_document, format_embedding_gemma_query,
    format_embedding_gemma_titled_document,
};
#[cfg(feature = "local-onnx")]
pub use providers::OnnxEmbedder;
pub use providers::{NoopEmbedder, OllamaEmbedder, OpenAiEmbedder};

pub trait Embedder: Send + Sync {
    fn model_name(&self) -> &str;
    fn embed_query(&self, text: &str) -> Result<Option<Vec<f32>>>;
    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Option<Vec<f32>>>>;
}
