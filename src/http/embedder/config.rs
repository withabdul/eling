use crate::core::config::{load_global_config, EmbedFileConfig};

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

fn non_empty_trimmed(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

fn env_non_empty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .as_deref()
        .and_then(|value| non_empty_trimmed(Some(value)))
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
        let global = load_global_config(None);
        Self::from_env_with_file(global.embed.as_ref(), fail_open)
    }

    pub fn from_env_with_file(file_cfg: Option<&EmbedFileConfig>, fail_open: bool) -> Self {
        Self::resolve_from_sources(
            file_cfg,
            env_non_empty("ELING_EMBED_PROVIDER"),
            env_non_empty("ELING_EMBED_MODEL"),
            env_non_empty("ELING_EMBED_URL"),
            env_non_empty("ELING_EMBED_API_KEY"),
            env_non_empty("ELING_EMBED_DIMS").and_then(|v| v.parse::<usize>().ok()),
            env_non_empty("ELING_EMBED_TIMEOUT_MS").and_then(|v| v.parse::<u64>().ok()),
            fail_open,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn resolve_from_sources(
        file_cfg: Option<&EmbedFileConfig>,
        env_provider: Option<String>,
        env_model: Option<String>,
        env_url: Option<String>,
        env_api_key: Option<String>,
        env_dims: Option<usize>,
        env_timeout_ms: Option<u64>,
        fail_open: bool,
    ) -> Self {
        let normalized_env_provider = env_provider.map(|v| v.to_lowercase());
        let file_provider = file_cfg
            .and_then(|c| non_empty_trimmed(c.provider.as_deref()))
            .map(|v| v.to_lowercase());
        let provider = normalized_env_provider
            .clone()
            .or_else(|| file_provider.clone())
            .unwrap_or_else(|| "none".to_string());
        let use_file_defaults = match (&normalized_env_provider, &file_provider) {
            (Some(_), Some(fp)) => *fp == provider,
            (Some(_), None) => false,
            (None, _) => true,
        };
        let fallback_cfg = if use_file_defaults { file_cfg } else { None };
        let model = env_model
            .or_else(|| fallback_cfg.and_then(|c| non_empty_trimmed(c.model.as_deref())))
            .unwrap_or_else(|| "embeddinggemma-2".to_string());
        let default_url = match provider.as_str() {
            "openai" | "openai-compatible" => "https://api.openai.com/v1".to_string(),
            _ => "http://127.0.0.1:11434".to_string(),
        };
        let base_url = env_url
            .or_else(|| fallback_cfg.and_then(|c| non_empty_trimmed(c.url.as_deref())))
            .unwrap_or(default_url);
        let api_key = env_api_key
            .or_else(|| fallback_cfg.and_then(|c| non_empty_trimmed(c.api_key.as_deref())));
        let target_dims = env_dims.or_else(|| fallback_cfg.and_then(|c| c.dims));
        let timeout_ms = env_timeout_ms
            .or_else(|| fallback_cfg.and_then(|c| c.timeout_ms))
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
        let global = load_global_config(None);
        Self::from_env_for_sleep_with_file(global.embed.as_ref())
    }

    pub fn from_env_for_sleep_with_file(file_cfg: Option<&EmbedFileConfig>) -> Self {
        let mut config = Self::from_env_with_file(file_cfg, true);
        let sleep_override = env_non_empty("ELING_SLEEP_EMBED_TIMEOUT_MS")
            .and_then(|v| v.parse::<u64>().ok())
            .or_else(|| file_cfg.and_then(|c| c.sleep_timeout_ms));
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
