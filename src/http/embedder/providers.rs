use serde::{Deserialize, Serialize};
use ureq::Agent;

#[cfg(feature = "local-onnx")]
use crate::core::domain::normalize_vector;
#[cfg(feature = "local-onnx")]
use crate::core::error::ElingError;
use crate::core::error::Result;
use crate::http::{build_agent, normalize_base_url};

use super::formatting::{
    finalize_embeddings, handle_embed_http_error, handle_embed_parse_error,
    prepare_document_inputs, prepare_query_input,
};
#[cfg(feature = "local-onnx")]
use super::formatting::{format_embedding_gemma_document, format_embedding_gemma_query};
use super::Embedder;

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
        Self {
            base_url: normalize_base_url(&base_url),
            model,
            target_dims,
            agent: build_agent(timeout_ms, 20),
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
        match self.agent.post(&url).send_json(&payload) {
            Ok(mut resp) => match resp.body_mut().read_json::<OllamaEmbedResponse>() {
                Ok(parsed) => Ok(finalize_embeddings(
                    parsed.embeddings,
                    inputs.len(),
                    self.target_dims,
                )),
                Err(err) => handle_embed_parse_error("ollama", err, self.fail_open, inputs.len()),
            },
            Err(err) => handle_embed_http_error("ollama", err, self.fail_open, inputs.len()),
        }
    }
}

impl Embedder for OllamaEmbedder {
    fn model_name(&self) -> &str {
        &self.model
    }

    fn embed_query(&self, text: &str) -> Result<Option<Vec<f32>>> {
        let formatted = prepare_query_input(&self.model, text);
        let mut results = self.call_embed(&[formatted])?;
        Ok(results.pop().flatten())
    }

    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        let formatted = prepare_document_inputs(&self.model, texts);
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
    #[serde(default)]
    index: Option<usize>,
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
        Self {
            base_url: normalize_base_url(&base_url),
            model,
            api_key,
            target_dims,
            agent: build_agent(timeout_ms, 20),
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
            Ok(mut resp) => match resp.body_mut().read_json::<OpenAiEmbedResponse>() {
                Ok(parsed) => {
                    let mut indexed: Vec<(usize, Vec<f32>)> = parsed
                        .data
                        .into_iter()
                        .enumerate()
                        .map(|(pos, item)| (item.index.unwrap_or(pos), item.embedding))
                        .collect();
                    indexed.sort_by_key(|(idx, _)| *idx);
                    let vectors: Vec<Vec<f32>> = indexed.into_iter().map(|(_, emb)| emb).collect();
                    Ok(finalize_embeddings(vectors, inputs.len(), self.target_dims))
                }
                Err(err) => handle_embed_parse_error("openai", err, self.fail_open, inputs.len()),
            },
            Err(err) => handle_embed_http_error("openai", err, self.fail_open, inputs.len()),
        }
    }
}

impl Embedder for OpenAiEmbedder {
    fn model_name(&self) -> &str {
        &self.model
    }

    fn embed_query(&self, text: &str) -> Result<Option<Vec<f32>>> {
        let formatted = prepare_query_input(&self.model, text);
        let mut results = self.call_embed(&[formatted])?;
        Ok(results.pop().flatten())
    }

    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Option<Vec<f32>>>> {
        let formatted = prepare_document_inputs(&self.model, texts);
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
        let options =
            fastembed::TextInitOptions::new(fastembed::EmbeddingModel::EmbeddingGemma300MQ4)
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
