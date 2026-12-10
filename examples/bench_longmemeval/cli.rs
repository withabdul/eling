use clap::Parser;
use std::fs;
use std::path::{Path, PathBuf};

use eling::core::error::{ElingError, Result};
#[cfg(feature = "local-onnx")]
use eling::http::embedder::OnnxEmbedder;
use eling::http::embedder::{Embedder, NoopEmbedder, OllamaEmbedder, OpenAiEmbedder};
use eling::retrieval::DEFAULT_MAX_ASSISTANT_TURNS;

use crate::llm_client::{normalize_thinking_level, ChatClientConfig, ChatProvider, HttpChatClient};
use crate::metrics::QaSummaryConfig;
use crate::qa::QaFocusMode;

#[derive(Debug, Parser)]
#[command(name = "bench_longmemeval", about = "LongMemEval retrieval benchmark")]
pub(crate) struct Args {
    #[arg(long)]
    pub(crate) dataset: Option<PathBuf>,

    #[arg(long, num_args = 1..)]
    pub(crate) merge_receipts: Vec<PathBuf>,

    #[arg(long, default_value_t = false)]
    pub(crate) e2e: bool,

    #[arg(long)]
    pub(crate) from_receipts: Option<PathBuf>,

    #[arg(long, default_value_t = false)]
    pub(crate) resume: bool,

    #[arg(long, default_value_t = 0)]
    pub(crate) limit: usize,

    #[arg(long, default_value_t = 0)]
    pub(crate) offset: usize,

    #[arg(long, default_value_t = 0)]
    pub(crate) shard_index: usize,

    #[arg(long, default_value_t = 1)]
    pub(crate) shard_count: usize,

    #[arg(long, default_value_t = 50)]
    pub(crate) top_k: usize,

    #[arg(long, default_value_t = 10)]
    pub(crate) qa_top_k: usize,

    #[arg(long, default_value_t = 0)]
    pub(crate) qa_max_context_chars: usize,

    #[arg(long, default_value = "off", env = "ELING_BENCH_QA_FOCUS_MODE")]
    pub(crate) qa_focus_mode: String,

    #[arg(
        long,
        default_value_t = DEFAULT_MAX_ASSISTANT_TURNS,
        env = "ELING_BENCH_QA_MAX_ASSISTANT_TURNS"
    )]
    pub(crate) qa_max_assistant_turns: usize,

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

    #[arg(
        long,
        default_value = "openai-compatible",
        env = "ELING_BENCH_ANSWER_PROVIDER"
    )]
    pub(crate) answer_provider: String,

    #[arg(long, env = "ELING_BENCH_ANSWER_URL")]
    pub(crate) answer_url: Option<String>,

    #[arg(long, default_value = "gpt-4o-mini", env = "ELING_BENCH_ANSWER_MODEL")]
    pub(crate) answer_model: String,

    #[arg(long, env = "ELING_BENCH_ANSWER_API_KEY")]
    pub(crate) answer_api_key: Option<String>,

    #[arg(long, default_value_t = 120_000)]
    pub(crate) answer_timeout_ms: u64,

    #[arg(long, default_value_t = 0.0)]
    pub(crate) answer_temperature: f32,

    #[arg(long, env = "ELING_BENCH_ANSWER_MAX_TOKENS")]
    pub(crate) answer_max_tokens: Option<u32>,

    #[arg(long, env = "ELING_BENCH_ANSWER_THINKING_LEVEL")]
    pub(crate) answer_thinking_level: Option<String>,

    #[arg(
        long,
        default_value = "openai-compatible",
        env = "ELING_BENCH_JUDGE_PROVIDER"
    )]
    pub(crate) judge_provider: String,

    #[arg(long, env = "ELING_BENCH_JUDGE_URL")]
    pub(crate) judge_url: Option<String>,

    #[arg(
        long,
        default_value = "gpt-4o-2024-08-06",
        env = "ELING_BENCH_JUDGE_MODEL"
    )]
    pub(crate) judge_model: String,

    #[arg(long, env = "ELING_BENCH_JUDGE_API_KEY")]
    pub(crate) judge_api_key: Option<String>,

    #[arg(long, default_value_t = 120_000)]
    pub(crate) judge_timeout_ms: u64,

    #[arg(long, env = "ELING_BENCH_JUDGE_MAX_TOKENS")]
    pub(crate) judge_max_tokens: Option<u32>,

    #[arg(long, env = "ELING_BENCH_JUDGE_THINKING_LEVEL")]
    pub(crate) judge_thinking_level: Option<String>,

    #[arg(long, default_value_t = 8)]
    pub(crate) llm_max_retries: usize,

    #[arg(long, default_value_t = 0)]
    pub(crate) llm_delay_ms: u64,

    #[arg(long)]
    pub(crate) receipts_out: Option<PathBuf>,

    #[arg(long)]
    pub(crate) summary_json: Option<PathBuf>,

    #[arg(long)]
    pub(crate) summary_md: Option<PathBuf>,

    #[arg(long, default_value_t = 10)]
    pub(crate) progress_every: usize,
}

pub(crate) fn resolve_max_tokens(
    explicit: Option<u32>,
    provider: ChatProvider,
    is_judge: bool,
    thinking_enabled: bool,
) -> Option<u32> {
    match explicit {
        Some(0) => None,
        Some(n) => Some(n),
        None => match (provider, is_judge, thinking_enabled) {
            (ChatProvider::Gemini, false, _) | (ChatProvider::OpenAiCompatible, false, true) => {
                Some(4096)
            }
            (ChatProvider::Gemini, true, _) | (ChatProvider::OpenAiCompatible, true, true) => {
                Some(1024)
            }
            (ChatProvider::OpenAiCompatible, false, false) => Some(512),
            (ChatProvider::OpenAiCompatible, true, false) => Some(32),
        },
    }
}

pub(crate) fn build_qa_clients(
    args: &Args,
) -> Result<(HttpChatClient, HttpChatClient, QaSummaryConfig)> {
    let ans_provider = ChatProvider::parse(&args.answer_provider)?;
    let judge_provider = ChatProvider::parse(&args.judge_provider)?;
    let ans_thinking = normalize_thinking_level(args.answer_thinking_level.as_deref())?;
    let judge_thinking = normalize_thinking_level(args.judge_thinking_level.as_deref())?;
    let ans_thinking_on = ans_thinking.as_deref().is_some_and(|lvl| lvl != "none");
    let judge_thinking_on = judge_thinking.as_deref().is_some_and(|lvl| lvl != "none");
    let ans_max_tokens =
        resolve_max_tokens(args.answer_max_tokens, ans_provider, false, ans_thinking_on);
    let judge_max_tokens = resolve_max_tokens(
        args.judge_max_tokens,
        judge_provider,
        true,
        judge_thinking_on,
    );

    let ans_cfg = resolve_chat_config(
        "answer",
        ans_provider,
        args.answer_url.as_deref(),
        &args.answer_model,
        args.answer_api_key.as_deref(),
        args.answer_timeout_ms,
        args.answer_temperature,
        ans_max_tokens,
        ans_thinking.clone(),
        args.llm_max_retries,
    )?;
    let judge_cfg = resolve_chat_config(
        "judge",
        judge_provider,
        args.judge_url.as_deref(),
        &args.judge_model,
        args.judge_api_key.as_deref(),
        args.judge_timeout_ms,
        0.0,
        judge_max_tokens,
        judge_thinking.clone(),
        args.llm_max_retries,
    )?;

    let focus_mode = QaFocusMode::parse(&args.qa_focus_mode)?;
    let mode = if args.from_receipts.is_some() {
        "replay_from_receipts"
    } else {
        "inline_e2e"
    };
    let qa_summary_cfg = QaSummaryConfig {
        mode: mode.to_string(),
        qa_top_k: args.qa_top_k,
        qa_max_context_chars: args.qa_max_context_chars,
        qa_focus_mode: focus_mode.as_str().to_string(),
        qa_max_assistant_turns: args.qa_max_assistant_turns,
        answer_provider: ans_cfg.provider.as_str().to_string(),
        answer_model: ans_cfg.model.clone(),
        answer_temperature: ans_cfg.temperature,
        answer_max_tokens: ans_max_tokens,
        answer_thinking_level: ans_thinking,
        judge_provider: judge_cfg.provider.as_str().to_string(),
        judge_model: judge_cfg.model.clone(),
        judge_max_tokens,
        judge_thinking_level: judge_thinking,
    };

    Ok((
        HttpChatClient::new(ans_cfg),
        HttpChatClient::new(judge_cfg),
        qa_summary_cfg,
    ))
}

#[allow(clippy::too_many_arguments)]
fn resolve_chat_config(
    role: &str,
    provider: ChatProvider,
    url_opt: Option<&str>,
    model: &str,
    explicit_key: Option<&str>,
    timeout_ms: u64,
    temperature: f32,
    max_tokens: Option<u32>,
    thinking_level: Option<String>,
    max_retries: usize,
) -> Result<ChatClientConfig> {
    let base_url = url_opt
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| provider.default_base_url().to_string());

    let api_key = explicit_key
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(str::to_string)
        .or_else(|| fallback_env_key(provider));

    if api_key.is_none() && is_remote_default_url(&base_url) {
        return Err(ElingError::InvalidInput(format!(
            "{role} API key is required for remote URL {base_url} (set --{role}-api-key or env var)"
        )));
    }

    Ok(ChatClientConfig {
        provider,
        base_url,
        model: model.to_string(),
        api_key,
        timeout_ms,
        temperature,
        max_tokens,
        thinking_level,
        max_retries,
    })
}

fn fallback_env_key(provider: ChatProvider) -> Option<String> {
    let var_name = match provider {
        ChatProvider::Gemini => "GEMINI_API_KEY",
        ChatProvider::OpenAiCompatible => "OPENAI_API_KEY",
    };
    std::env::var(var_name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn is_remote_default_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.contains("api.openai.com") || lower.contains("generativelanguage.googleapis.com")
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
