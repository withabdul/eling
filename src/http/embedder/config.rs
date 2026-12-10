#[cfg(feature = "local-onnx")]
use super::OnnxEmbedder;
use super::{Embedder, NoopEmbedder, OllamaEmbedder, OpenAiEmbedder};

const SLEEP_EMBED_DEFAULT_TIMEOUT_MS: u64 = 15_000;

pub(crate) fn resolve_sleep_embed_timeout_ms(
    base_timeout_ms: u64,
    sleep_override: Option<u64>,
) -> u64 {
    sleep_override.unwrap_or_else(|| base_timeout_ms.max(SLEEP_EMBED_DEFAULT_TIMEOUT_MS))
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

    pub fn from_env_for_sleep() -> Self {
        let mut config = Self::from_env(true);
        let sleep_override = std::env::var("ELING_SLEEP_EMBED_TIMEOUT_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok());
        config.timeout_ms = resolve_sleep_embed_timeout_ms(config.timeout_ms, sleep_override);
        config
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
