use serde::{Deserialize, Serialize};
use std::time::Duration;
use ureq::Agent;

use crate::domain::normalize_vector;
use crate::error::{ElingError, Result};

pub trait Embedder: Send + Sync {
    fn model_name(&self) -> &str;
    fn embed_query(&self, text: &str) -> Result<Option<Vec<f32>>>;
    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Option<Vec<f32>>>>;
}

pub fn format_embedding_gemma_query(text: &str) -> String {
    format!("task: search result | query: {}", text.trim())
}

pub fn format_embedding_gemma_document(text: &str) -> String {
    format!("title: none | text: {}", text.trim())
}

#[derive(Debug, Clone)]
pub struct EmbedderConfig {
    pub provider: String,
    pub model: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub target_dims: Option<usize>,
    pub timeout_ms: u64,
    pub fail_open: bool,
}

impl EmbedderConfig {
    pub fn from_env(fail_open: bool) -> Self {
        let provider = std::env::var("ELING_EMBED_PROVIDER")
            .unwrap_or_else(|_| "none".to_string())
            .to_lowercase();
        let model = std::env::var("ELING_EMBED_MODEL")
            .unwrap_or_else(|_| "embeddinggemma-2".to_string());
        let default_url = match provider.as_str() {
            "openai" => "https://api.openai.com/v1".to_string(),
            _ => "http://127.0.0.1:11434".to_string(),
        };
        let base_url = std::env::var("ELING_EMBED_URL").unwrap_or(default_url);
        let api_key = std::env::var("ELING_EMBED_API_KEY").ok();
        let target_dims = std::env::var("ELING_EMBED_DIMS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok());
        let timeout_ms = std::env::var("ELING_EMBED_TIMEOUT_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(if fail_open { 150 } else { 15_000 });
        Self {
            provider,
            model,
            base_url,
            api_key,
            target_dims,
            timeout_ms,
            fail_open,
        }
    }

    pub fn build(&self) -> Box<dyn Embedder> {
        match self.provider.as_str() {
            "ollama" => Box::new(OllamaEmbedder::new(
                self.base_url.clone(),
                self.model.clone(),
                self.target_dims,
                self.timeout_ms,
                self.fail_open,
            )),
            "openai" | "openai-compatible" => Box::new(OpenAiEmbedder::new(
                self.base_url.clone(),
                self.model.clone(),
                self.api_key.clone(),
                self.target_dims,
                self.timeout_ms,
                self.fail_open,
            )),
            #[cfg(feature = "local-onnx")]
            "onnx" | "local-onnx" => match OnnxEmbedder::new(self.target_dims) {
                Ok(embedder) => Box::new(embedder),
                Err(_) => Box::new(NoopEmbedder),
            },
            _ => Box::new(NoopEmbedder),
        }
    }
}

pub struct NoopEmbedder;

impl Embedder for NoopEmbedder {
    fn model_name(&self) -> &str {
        "none"
    }

    fn embed_query(&self, _text: &str) -> Result<Option<Vec<f32>>> {
        Ok(None)
    }

    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        Ok(vec![None; texts.len()])
    }
}

pub struct OllamaEmbedder {
    base_url: String,
    model: String,
    target_dims: Option<usize>,
    agent: Agent,
    fail_open: bool,
}

#[derive(Serialize)]
struct OllamaEmbedRequest<'a> {
    model: &'a str,
    input: &'a [String],
}

#[derive(Deserialize)]
struct OllamaEmbedResponse {
    embeddings: Vec<Vec<f32>>,
}

impl OllamaEmbedder {
    pub fn new(
        base_url: String,
        model: String,
        target_dims: Option<usize>,
        timeout_ms: u64,
        fail_open: bool,
    ) -> Self {
        let config = Agent::config_builder()
            .timeout_global(Some(Duration::from_millis(timeout_ms.max(20))))
            .build();
        let agent = Agent::new_with_config(config);
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            model,
            target_dims,
            agent,
            fail_open,
        }
    }

    fn call_embed(&self, inputs: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }
        let url = format!("{}/api/embed", self.base_url);
        let payload = OllamaEmbedRequest {
            model: &self.model,
            input: inputs,
        };
        let response = self.agent.post(&url).send_json(&payload);
        match response {
            Ok(mut resp) => {
                let parsed: OllamaEmbedResponse = resp
                    .body_mut()
                    .read_json()
                    .map_err(|e| ElingError::Embedding(e.to_string()))?;
                let mut out = Vec::with_capacity(inputs.len());
                for vec in parsed.embeddings {
                    out.push(Some(normalize_vector(&vec, self.target_dims)));
                }
                while out.len() < inputs.len() {
                    out.push(None);
                }
                Ok(out)
            }
            Err(_) if self.fail_open => Ok(vec![None; inputs.len()]),
            Err(e) => Err(ElingError::Http(e.to_string())),
        }
    }
}

impl Embedder for OllamaEmbedder {
    fn model_name(&self) -> &str {
        &self.model
    }

    fn embed_query(&self, text: &str) -> Result<Option<Vec<f32>>> {
        let formatted = if self.model.to_lowercase().contains("gemma") {
            format_embedding_gemma_query(text)
        } else {
            text.trim().to_string()
        };
        let mut results = self.call_embed(&[formatted])?;
        Ok(results.pop().flatten())
    }

    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        let formatted: Vec<String> = if self.model.to_lowercase().contains("gemma") {
            texts
                .iter()
                .map(|t| format_embedding_gemma_document(t))
                .collect()
        } else {
            texts.to_vec()
        };
        self.call_embed(&formatted)
    }
}

pub struct OpenAiEmbedder {
    base_url: String,
    model: String,
    api_key: Option<String>,
    target_dims: Option<usize>,
    agent: Agent,
    fail_open: bool,
}

#[derive(Serialize)]
struct OpenAiEmbedRequest<'a> {
    model: &'a str,
    input: &'a [String],
}

#[derive(Deserialize)]
struct OpenAiEmbedResponse {
    data: Vec<OpenAiEmbedItem>,
}

#[derive(Deserialize)]
struct OpenAiEmbedItem {
    embedding: Vec<f32>,
}

impl OpenAiEmbedder {
    pub fn new(
        base_url: String,
        model: String,
        api_key: Option<String>,
        target_dims: Option<usize>,
        timeout_ms: u64,
        fail_open: bool,
    ) -> Self {
        let config = Agent::config_builder()
            .timeout_global(Some(Duration::from_millis(timeout_ms.max(20))))
            .build();
        let agent = Agent::new_with_config(config);
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            model,
            api_key,
            target_dims,
            agent,
            fail_open,
        }
    }

    fn call_embed(&self, inputs: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }
        let url = format!("{}/embeddings", self.base_url);
        let payload = OpenAiEmbedRequest {
            model: &self.model,
            input: inputs,
        };
        let mut req = self.agent.post(&url);
        if let Some(ref key) = self.api_key {
            req = req.header("Authorization", format!("Bearer {key}"));
        }
        match req.send_json(&payload) {
            Ok(mut resp) => {
                let parsed: OpenAiEmbedResponse = resp
                    .body_mut()
                    .read_json()
                    .map_err(|e| ElingError::Embedding(e.to_string()))?;
                let mut out = Vec::with_capacity(inputs.len());
                for item in parsed.data {
                    out.push(Some(normalize_vector(&item.embedding, self.target_dims)));
                }
                while out.len() < inputs.len() {
                    out.push(None);
                }
                Ok(out)
            }
            Err(_) if self.fail_open => Ok(vec![None; inputs.len()]),
            Err(e) => Err(ElingError::Http(e.to_string())),
        }
    }
}

impl Embedder for OpenAiEmbedder {
    fn model_name(&self) -> &str {
        &self.model
    }

    fn embed_query(&self, text: &str) -> Result<Option<Vec<f32>>> {
        let formatted = if self.model.to_lowercase().contains("gemma") {
            format_embedding_gemma_query(text)
        } else {
            text.trim().to_string()
        };
        let mut results = self.call_embed(&[formatted])?;
        Ok(results.pop().flatten())
    }

    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        let formatted: Vec<String> = if self.model.to_lowercase().contains("gemma") {
            texts
                .iter()
                .map(|t| format_embedding_gemma_document(t))
                .collect()
        } else {
            texts.to_vec()
        };
        self.call_embed(&formatted)
    }
}

#[cfg(feature = "local-onnx")]
pub struct OnnxEmbedder {
    model: std::sync::Mutex<fastembed::TextEmbedding>,
    target_dims: Option<usize>,
}

#[cfg(feature = "local-onnx")]
impl OnnxEmbedder {
    pub fn new(target_dims: Option<usize>) -> Result<Self> {
        let options = fastembed::TextInitOptions::new(fastembed::EmbeddingModel::EmbeddingGemma300MQ4)
            .with_show_download_progress(false);
        let model = fastembed::TextEmbedding::try_new(options)
            .map_err(|e| ElingError::Embedding(e.to_string()))?;
        Ok(Self {
            model: std::sync::Mutex::new(model),
            target_dims,
        })
    }
}

#[cfg(feature = "local-onnx")]
impl Embedder for OnnxEmbedder {
    fn model_name(&self) -> &str {
        "embeddinggemma-300m-q4-onnx"
    }

    fn embed_query(&self, text: &str) -> Result<Option<Vec<f32>>> {
        let formatted = format_embedding_gemma_query(text);
        let mut guard = self
            .model
            .lock()
            .map_err(|_| ElingError::Embedding("onnx mutex poisoned".to_string()))?;
        let mut vectors = guard
            .embed(vec![formatted], None)
            .map_err(|e| ElingError::Embedding(e.to_string()))?;
        Ok(vectors
            .pop()
            .map(|v| normalize_vector(&v, self.target_dims)))
    }

    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let formatted: Vec<String> = texts
            .iter()
            .map(|t| format_embedding_gemma_document(t))
            .collect();
        let mut guard = self
            .model
            .lock()
            .map_err(|_| ElingError::Embedding("onnx mutex poisoned".to_string()))?;
        let vectors = guard
            .embed(formatted, None)
            .map_err(|e| ElingError::Embedding(e.to_string()))?;
        Ok(vectors
            .into_iter()
            .map(|v| Some(normalize_vector(&v, self.target_dims)))
            .collect())
    }
}
