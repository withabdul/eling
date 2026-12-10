mod client;
mod config;
mod prompts;

use serde::{Deserialize, Serialize};

use crate::core::domain::{ItemType, MemoryEvent, MemoryItem};
use crate::core::error::Result;

pub use client::{GeminiLlm, OpenAiCompatibleLlm};
pub use config::LlmConfig;
pub use prompts::parse_llm_candidates;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractedCandidate {
    pub item_type: ItemType,
    pub content: String,
    pub source_event_ids: Vec<String>,
    pub valid_from: Option<String>,
    pub supersedes_hint: Option<String>,
    pub confidence: f64,
    #[serde(default)]
    pub entities: Vec<(String, String)>,
}

pub trait LlmConsolidationClient: Send + Sync {
    fn extract_items(&self, events: &[MemoryEvent]) -> Result<Vec<ExtractedCandidate>>;

    fn summarize_cluster(&self, day_key: &str, items: &[MemoryItem]) -> Result<Option<String>> {
        let _ = (day_key, items);
        Ok(None)
    }
}
