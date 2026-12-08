mod dataset;
mod embed_cache;
mod evaluate;
mod llm_client;
mod metrics;
mod qa;
mod report;

#[cfg(test)]
mod tests;

use clap::Parser;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use eling::core::error::{ElingError, Result};
#[cfg(feature = "local-onnx")]
use eling::http::embedder::OnnxEmbedder;
use eling::http::embedder::{Embedder, NoopEmbedder, OllamaEmbedder, OpenAiEmbedder};

use dataset::LongMemCase;
use embed_cache::EmbedCache;
use evaluate::{evaluate_case, evaluate_replay_case, QaRunner};
use llm_client::{normalize_thinking_level, ChatClientConfig, ChatProvider, HttpChatClient};
use metrics::{
    accumulate_receipt, finalize_by_type, BenchSummary, CaseReceipt, MetricAccumulator,
    QaSummaryConfig,
};
use report::{run_merge_receipts, write_summary_outputs};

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

    #[arg(long, default_value_t = false)]
    pub(crate) no_facets: bool,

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

struct AccState {
    all: MetricAccumulator,
    answerable: MetricAccumulator,
    abstention: MetricAccumulator,
    by_type: BTreeMap<String, MetricAccumulator>,
    completed_ids: HashSet<String>,
}

impl AccState {
    fn new() -> Self {
        Self {
            all: MetricAccumulator::default(),
            answerable: MetricAccumulator::default(),
            abstention: MetricAccumulator::default(),
            by_type: BTreeMap::new(),
            completed_ids: HashSet::new(),
        }
    }

    fn record(&mut self, receipt: &CaseReceipt) {
        accumulate_receipt(
            receipt,
            receipt.to_scores(),
            &mut self.all,
            &mut self.answerable,
            &mut self.abstention,
            &mut self.by_type,
        );
    }
}

fn main() {
    if let Err(err) = run() {
        eprintln!("bench_longmemeval error: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args = Args::parse();
    if !args.merge_receipts.is_empty() {
        return run_merge_receipts(&args);
    }

    let dataset_path = args.dataset.as_ref().ok_or_else(|| {
        ElingError::InvalidInput("--dataset is required unless --merge-receipts is set".to_string())
    })?;
    if args.shard_count == 0 || args.shard_index >= args.shard_count {
        return Err(ElingError::InvalidInput(format!(
            "invalid shard configuration: index={} count={}",
            args.shard_index, args.shard_count
        )));
    }

    let cases = load_and_slice_cases(dataset_path, &args)?;
    if let Some(ref receipts_path) = args.from_receipts {
        return run_replay_mode(&args, dataset_path, receipts_path, &cases);
    }
    run_inline_mode(&args, dataset_path, &cases)
}

fn load_and_slice_cases(dataset_path: &Path, args: &Args) -> Result<Vec<LongMemCase>> {
    let raw_json = fs::read_to_string(dataset_path)?;
    let mut cases: Vec<LongMemCase> = serde_json::from_str(&raw_json)?;
    if args.offset > 0 {
        cases = cases.into_iter().skip(args.offset).collect();
    }
    if args.limit > 0 && cases.len() > args.limit {
        cases.truncate(args.limit);
    }
    if args.shard_count > 1 {
        cases = cases
            .into_iter()
            .enumerate()
            .filter(|(idx, _)| idx % args.shard_count == args.shard_index)
            .map(|(_, case)| case)
            .collect();
    }
    Ok(cases)
}

fn open_receipt_writer_and_resume(
    args: &Args,
    acc: &mut AccState,
) -> Result<Option<BufWriter<File>>> {
    let Some(ref path) = args.receipts_out else {
        return Ok(None);
    };
    if args.resume && path.exists() {
        let file = File::open(path)?;
        let reader = BufReader::new(file);
        for line in reader.lines() {
            let trimmed = line?;
            if trimmed.trim().is_empty() {
                continue;
            }
            let receipt: CaseReceipt = serde_json::from_str(&trimmed)?;
            if acc.completed_ids.insert(receipt.question_id.clone()) {
                acc.record(&receipt);
            }
        }
        let append_file = OpenOptions::new().create(true).append(true).open(path)?;
        return Ok(Some(BufWriter::new(append_file)));
    }
    ensure_parent_dir(path)?;
    Ok(Some(BufWriter::new(File::create(path)?)))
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

fn build_qa_clients(args: &Args) -> Result<(HttpChatClient, HttpChatClient, QaSummaryConfig)> {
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

    let mode = if args.from_receipts.is_some() {
        "replay_from_receipts"
    } else {
        "inline_e2e"
    };
    let qa_summary_cfg = QaSummaryConfig {
        mode: mode.to_string(),
        qa_top_k: args.qa_top_k,
        qa_max_context_chars: args.qa_max_context_chars,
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

fn run_replay_mode(
    args: &Args,
    dataset_path: &Path,
    receipts_path: &Path,
    cases: &[LongMemCase],
) -> Result<()> {
    if args.qa_top_k > 10 {
        return Err(ElingError::InvalidInput(
            "replay mode supports --qa-top-k <= 10 because retrieval receipts store top10_session_ids; use --e2e inline mode for larger qa_top_k".to_string(),
        ));
    }

    let started = Instant::now();
    let prior_map = load_prior_receipts(receipts_path)?;
    let (answerer, judge, qa_summary_cfg) = build_qa_clients(args)?;
    let runner = QaRunner {
        answerer: &answerer,
        judge: &judge,
        qa_top_k: args.qa_top_k,
        qa_max_context_chars: args.qa_max_context_chars,
        delay_ms: args.llm_delay_ms,
    };

    let mut acc = AccState::new();
    let mut writer = open_receipt_writer_and_resume(args, &mut acc)?;
    let total = cases.len();
    eprintln!(
        "Starting LongMemEval E2E QA replay: cases={total}, resumed={}, shard={}/{}, qa_top_k={}, answer={}/{}, judge={}/{}",
        acc.completed_ids.len(),
        args.shard_index,
        args.shard_count,
        args.qa_top_k,
        qa_summary_cfg.answer_provider,
        qa_summary_cfg.answer_model,
        qa_summary_cfg.judge_provider,
        qa_summary_cfg.judge_model
    );

    for (idx, case) in cases.iter().enumerate() {
        if acc.completed_ids.contains(&case.question_id) {
            continue;
        }
        let prior = prior_map.get(&case.question_id).ok_or_else(|| {
            ElingError::InvalidInput(format!(
                "missing prior receipt for question_id={}",
                case.question_id
            ))
        })?;
        let receipt = evaluate_replay_case(case, prior, &runner)?;
        acc.record(&receipt);

        if let Some(ref mut w) = writer {
            writeln!(w, "{}", serde_json::to_string(&receipt)?)?;
            w.flush()?;
        }
        log_progress(args, &acc, idx + 1, total, None, &started, true);
    }

    let summary = BenchSummary {
        benchmark: "LongMemEval".to_string(),
        evaluation_type: "e2e_qa".to_string(),
        dataset: dataset_path.display().to_string(),
        embed_provider: args.embed_provider.clone(),
        embed_model: if args.embed_provider == "none" {
            "none".to_string()
        } else {
            args.embed_model.clone()
        },
        embed_dims: args.embed_dims,
        sleep_enabled: args.sleep,
        facets_enabled: !args.no_facets,
        top_k: args.top_k,
        total_cases: total,
        elapsed_secs: started.elapsed().as_secs_f64(),
        embed_cache_hits: 0,
        embed_cache_misses: 0,
        qa_config: Some(qa_summary_cfg),
        all_cases: acc.all.finalize(),
        answerable_cases: acc.answerable.finalize(),
        abstention_cases: acc.abstention.finalize(),
        by_question_type: finalize_by_type(acc.by_type),
    };
    write_summary_outputs(args, &summary)
}

fn load_prior_receipts(path: &Path) -> Result<HashMap<String, CaseReceipt>> {
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    let mut map = HashMap::new();
    for line in reader.lines() {
        let trimmed = line?;
        if trimmed.trim().is_empty() {
            continue;
        }
        let receipt: CaseReceipt = serde_json::from_str(&trimmed)?;
        map.insert(receipt.question_id.clone(), receipt);
    }
    Ok(map)
}

fn run_inline_mode(args: &Args, dataset_path: &Path, cases: &[LongMemCase]) -> Result<()> {
    let started = Instant::now();
    let embedder = build_embedder(args)?;
    let use_embeddings = embedder.model_name() != "none";
    let mut cache = EmbedCache::open(args.embed_cache.as_deref())?;

    let qa_clients = if args.e2e {
        Some(build_qa_clients(args)?)
    } else {
        None
    };

    let mut acc = AccState::new();
    let mut writer = open_receipt_writer_and_resume(args, &mut acc)?;
    let total = cases.len();
    eprintln!(
        "Starting LongMemEval {} benchmark: cases={total}, resumed={}, shard={}/{}, provider={}, model={}, sleep={}, facets={}",
        if args.e2e { "E2E QA" } else { "retrieval" },
        acc.completed_ids.len(),
        args.shard_index,
        args.shard_count,
        args.embed_provider,
        embedder.model_name(),
        args.sleep,
        !args.no_facets
    );

    let qa_runner = qa_clients.as_ref().map(|(ans, jdg, _)| QaRunner {
        answerer: ans,
        judge: jdg,
        qa_top_k: args.qa_top_k,
        qa_max_context_chars: args.qa_max_context_chars,
        delay_ms: args.llm_delay_ms,
    });

    for (idx, case) in cases.iter().enumerate() {
        if acc.completed_ids.contains(&case.question_id) {
            continue;
        }
        let (receipt, _) = evaluate_case(
            case,
            args,
            embedder.as_ref(),
            use_embeddings,
            &mut cache,
            qa_runner.as_ref(),
        )?;
        acc.record(&receipt);

        if let Some(ref mut w) = writer {
            writeln!(w, "{}", serde_json::to_string(&receipt)?)?;
            if args.e2e {
                w.flush()?;
            }
        }
        log_progress(args, &acc, idx + 1, total, Some(&cache), &started, args.e2e);
    }

    if let Some(ref mut w) = writer {
        w.flush()?;
    }

    let qa_config = qa_clients.map(|(_, _, cfg)| cfg);
    let summary = BenchSummary {
        benchmark: "LongMemEval".to_string(),
        evaluation_type: if args.e2e {
            "e2e_qa".to_string()
        } else {
            "retrieval_only".to_string()
        },
        dataset: dataset_path.display().to_string(),
        embed_provider: args.embed_provider.clone(),
        embed_model: embedder.model_name().to_string(),
        embed_dims: args.embed_dims,
        sleep_enabled: args.sleep,
        facets_enabled: !args.no_facets,
        top_k: args.top_k,
        total_cases: total,
        elapsed_secs: started.elapsed().as_secs_f64(),
        embed_cache_hits: cache.hits,
        embed_cache_misses: cache.misses,
        qa_config,
        all_cases: acc.all.finalize(),
        answerable_cases: acc.answerable.finalize(),
        abstention_cases: acc.abstention.finalize(),
        by_question_type: finalize_by_type(acc.by_type),
    };

    write_summary_outputs(args, &summary)
}

fn log_progress(
    args: &Args,
    acc: &AccState,
    done: usize,
    total: usize,
    cache: Option<&EmbedCache>,
    started: &Instant,
    e2e: bool,
) {
    if args.progress_every == 0 || (done % args.progress_every != 0 && done != total) {
        return;
    }
    let interim = acc.all.finalize();
    let (hits, misses) = cache.map(|c| (c.hits, c.misses)).unwrap_or((0, 0));
    if e2e {
        let qa_acc = interim.qa_accuracy.unwrap_or(0.0) * 100.0;
        eprintln!(
            "[shard {}/{} {done}/{total}] qa_acc={qa_acc:.1}% ({}/{}) cov@5={:.1}% cov@10={:.1}% all@5={:.1}% tokens={} elapsed={:.1}s",
            args.shard_index,
            args.shard_count,
            interim.qa_correct,
            interim.qa_evaluated,
            interim.coverage_5 * 100.0,
            interim.coverage_10 * 100.0,
            interim.strict_all_5 * 100.0,
            interim.total_prompt_tokens + interim.total_completion_tokens,
            started.elapsed().as_secs_f64()
        );
    } else {
        eprintln!(
            "[shard {}/{} {done}/{total}] cov@5={:.1}% any@5={:.1}% strict@5={:.1}% cov@10={:.1}% ndcg@5={:.3} cache_hit={}/{} elapsed={:.1}s",
            args.shard_index,
            args.shard_count,
            interim.coverage_5 * 100.0,
            interim.recall_any_5 * 100.0,
            interim.strict_all_5 * 100.0,
            interim.coverage_10 * 100.0,
            interim.ndcg_5,
            hits,
            hits + misses,
            started.elapsed().as_secs_f64()
        );
    }
}

fn build_embedder(args: &Args) -> Result<Box<dyn Embedder>> {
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
