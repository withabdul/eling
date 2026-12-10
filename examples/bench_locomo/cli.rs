use clap::Parser;
use std::fs;
use std::path::{Path, PathBuf};

use eling::core::error::{ElingError, Result};
#[cfg(feature = "local-onnx")]
use eling::http::embedder::OnnxEmbedder;
use eling::http::embedder::{Embedder, NoopEmbedder, OllamaEmbedder, OpenAiEmbedder};

#[derive(Debug, Parser)]
#[command(
    name = "bench_locomo",
    about = "LoCoMo session-level retrieval benchmark"
)]
pub(crate) struct Args {
    #[arg(long)]
    pub(crate) dataset: PathBuf,

    #[arg(long, default_value_t = 0)]
    pub(crate) sample_limit: usize,

    #[arg(long, default_value_t = 50)]
    pub(crate) top_k: usize,

    #[arg(long, default_value = "none", env = "ELING_EMBED_PROVIDER")]
    pub(crate) embed_provider: String,

    #[arg(
        long,
        default_value = "http://127.0.0.1:8080/v1",
        env = "ELING_EMBED_URL"
    )]
    pub(crate) embed_url: String,

    #[arg(long, default_value = "embeddinggemma-2", env = "ELING_EMBED_MODEL")]
    pub(crate) embed_model: String,

    #[arg(long, env = "ELING_EMBED_API_KEY")]
    pub(crate) embed_api_key: Option<String>,

    #[arg(long, env = "ELING_EMBED_DIMS")]
    pub(crate) embed_dims: Option<usize>,

    #[arg(long, default_value_t = 120_000)]
    pub(crate) embed_timeout_ms: u64,

    #[arg(long, default_value_t = 16)]
    pub(crate) embed_batch_size: usize,

    #[arg(long, default_value_t = 12_000)]
    pub(crate) embed_batch_chars: usize,

    #[arg(long, default_value_t = 2_000)]
    pub(crate) embed_max_chars: usize,

    #[arg(long)]
    pub(crate) embed_cache: Option<PathBuf>,

    #[arg(long, default_value_t = false)]
    pub(crate) sleep: bool,

    #[arg(long)]
    pub(crate) receipts_out: Option<PathBuf>,

    #[arg(long)]
    pub(crate) summary_json: Option<PathBuf>,

    #[arg(long)]
    pub(crate) summary_md: Option<PathBuf>,
}

pub(crate) fn build_embedder(args: &Args) -> Result<Box<dyn Embedder>> {
    match args.embed_provider.to_lowercase().as_str() {
        "none" => Ok(Box::new(NoopEmbedder)),
        "openai" | "openai-compatible" => Ok(Box::new(OpenAiEmbedder::new(
            args.embed_url.clone(),
            args.embed_model.clone(),
            args.embed_api_key.clone(),
            args.embed_dims,
            args.embed_timeout_ms,
            false,
        ))),
        "ollama" => Ok(Box::new(OllamaEmbedder::new(
            args.embed_url.clone(),
            args.embed_model.clone(),
            args.embed_dims,
            args.embed_timeout_ms,
            false,
        ))),
        "local-onnx" | "onnx" => {
            #[cfg(feature = "local-onnx")]
            {
                Ok(Box::new(OnnxEmbedder::new(args.embed_dims)?))
            }
            #[cfg(not(feature = "local-onnx"))]
            {
                Err(ElingError::InvalidInput(
                    "local-onnx requires building with --features local-onnx".to_string(),
                ))
            }
        }
        other => Err(ElingError::InvalidInput(format!(
            "unsupported embed provider: {other}"
        ))),
    }
}

pub(crate) fn ensure_parent_dir(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    Ok(())
}
