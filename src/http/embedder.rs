use serde::{Deserialize, Serialize};
use ureq::Agent;

use crate::core::domain::normalize_vector;
use crate::core::error::{ElingError, Result};
use crate::http::{build_agent, normalize_base_url};

pub trait Embedder: Send + Sync {
    fn model_name(&self) -> &str;
    fn embed_query(&self, text: &str) -> Result<Option<Vec<f32>>>;
    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Option<Vec<f32>>>>;
}

pub fn format_embedding_gemma_query(text: &str) -> String {
    format!("task: search result | query: {}", text.trim())
}

pub fn format_embedding_gemma_document(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.starts_with("title: ") && trimmed.contains(" | text: ") {
        trimmed.to_string()
    } else {
        format!("title: none | text: {trimmed}")
    }
}

pub fn format_embedding_gemma_titled_document(title: &str, text: &str) -> String {
    let clean_title = title.trim();
    let title_part = if clean_title.is_empty() {
        "none"
    } else {
        clean_title
    };
    format!("title: {title_part} | text: {}", text.trim())
}

fn prepare_query_input(model: &str, text: &str) -> String {
    if model.to_lowercase().contains("gemma") {
        format_embedding_gemma_query(text)
    } else {
        text.trim().to_string()
    }
}

fn prepare_document_inputs(model: &str, texts: &[String]) -> Vec<String> {
    if model.to_lowercase().contains("gemma") {
        texts
            .iter()
            .map(|t| format_embedding_gemma_document(t))
            .collect()
    } else {
        texts.to_vec()
    }
}

fn finalize_embeddings(
    raw_vectors: Vec<Vec<f32>>,
    expected_len: usize,
    target_dims: Option<usize>,
) -> Vec<Option<Vec<f32>>> {
    let mut out = Vec::with_capacity(expected_len);
    for vec in raw_vectors.into_iter().take(expected_len) {
        out.push(Some(normalize_vector(&vec, target_dims)));
    }
    while out.len() < expected_len {
        out.push(None);
    }
    out
}

fn handle_embed_http_error(
    provider: &str,
    err: ureq::Error,
    fail_open: bool,
    count: usize,
) -> Result<Vec<Option<Vec<f32>>>> {
    if fail_open {
        eprintln!(
            "eling warning: {provider} embedding request failed ({err}), continuing fail-open"
        );
        Ok(vec![None; count])
    } else {
        Err(ElingError::Http(err.to_string()))
    }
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
        let model =
            std::env::var("ELING_EMBED_MODEL").unwrap_or_else(|_| "embeddinggemma-2".to_string());
        let default_url = match provider.as_str() {
            "openai" | "openai-compatible" => "https://api.openai.com/v1".to_string(),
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
                Err(err) => {
                    eprintln!(
                        "eling warning: failed to initialize local-onnx embedder ({err}), falling back to noop"
                    );
                    Box::new(NoopEmbedder)
                }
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
            Ok(mut resp) => {
                let parsed: OllamaEmbedResponse = resp
                    .body_mut()
                    .read_json()
                    .map_err(|e| ElingError::Embedding(e.to_string()))?;
                Ok(finalize_embeddings(
                    parsed.embeddings,
                    inputs.len(),
                    self.target_dims,
                ))
            }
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
            Ok(mut resp) => {
                let parsed: OpenAiEmbedResponse = resp
                    .body_mut()
                    .read_json()
                    .map_err(|e| ElingError::Embedding(e.to_string()))?;
                let vectors: Vec<Vec<f32>> = parsed.data.into_iter().map(|i| i.embedding).collect();
                Ok(finalize_embeddings(vectors, inputs.len(), self.target_dims))
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::test_support::spawn_mock_http_server;

    #[test]
    fn ollama_embedder_formats_gemma_prefix_and_truncates_dims() -> Result<()> {
        let (base_url, handle) =
            spawn_mock_http_server("200 OK", r#"{"embeddings":[[3.0,4.0,99.0]]}"#.to_string());
        let embedder = OllamaEmbedder::new(
            base_url,
            "embeddinggemma-2".to_string(),
            Some(2),
            2_000,
            false,
        );

        let vector = embedder
            .embed_query("sqlite wal")?
            .expect("embedding returned");
        assert_eq!(vector.len(), 2);
        assert!((vector[0] - 0.6).abs() < 1e-5);
        assert!((vector[1] - 0.8).abs() < 1e-5);

        let raw_req = handle.join().expect("server thread joined");
        assert!(raw_req.contains("POST /api/embed"));
        assert!(raw_req.contains("task: search result | query: sqlite wal"));
        Ok(())
    }

    #[test]
    fn openai_embedder_sends_bearer_token_and_pads_missing_vectors() -> Result<()> {
        let (base_url, handle) = spawn_mock_http_server(
            "200 OK",
            r#"{"data":[{"embedding":[0.0,5.0]}]}"#.to_string(),
        );
        let embedder = OpenAiEmbedder::new(
            base_url,
            "text-embedding-3-small".to_string(),
            Some("secret-key".to_string()),
            None,
            2_000,
            false,
        );

        let docs = vec!["doc one".to_string(), "doc two".to_string()];
        let vectors = embedder.embed_documents(&docs)?;
        assert_eq!(vectors.len(), 2);
        assert!(vectors[0].is_some());
        assert!(vectors[1].is_none());

        let raw_req = handle.join().expect("server thread joined");
        assert!(raw_req.contains("POST /embeddings"));
        assert!(
            raw_req.contains("Authorization: Bearer secret-key")
                || raw_req.contains("authorization: Bearer secret-key")
        );
        Ok(())
    }

    #[test]
    fn embedder_respects_fail_open_and_fail_closed() -> Result<()> {
        let (base_url_open, h_open) = spawn_mock_http_server(
            "500 Internal Server Error",
            r#"{"error":"boom"}"#.to_string(),
        );
        let fail_open = OllamaEmbedder::new(
            base_url_open,
            "embeddinggemma-2".to_string(),
            None,
            1_000,
            true,
        );
        assert!(fail_open.embed_query("hello")?.is_none());
        let _ = h_open.join();

        let (base_url_closed, h_closed) = spawn_mock_http_server(
            "500 Internal Server Error",
            r#"{"error":"boom"}"#.to_string(),
        );
        let fail_closed = OllamaEmbedder::new(
            base_url_closed,
            "embeddinggemma-2".to_string(),
            None,
            1_000,
            false,
        );
        assert!(fail_closed.embed_query("hello").is_err());
        let _ = h_closed.join();
        Ok(())
    }
}
