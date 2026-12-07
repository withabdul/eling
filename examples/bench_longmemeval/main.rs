mod dataset;
mod embed_cache;
mod evaluate;
mod metrics;
mod report;

#[cfg(test)]
mod tests;

use clap::Parser;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use eling::core::error::{ElingError, Result};
#[cfg(feature = "local-onnx")]
use eling::http::embedder::OnnxEmbedder;
use eling::http::embedder::{Embedder, NoopEmbedder, OllamaEmbedder, OpenAiEmbedder};

use dataset::LongMemCase;
use embed_cache::EmbedCache;
use evaluate::evaluate_case;
use metrics::{accumulate_receipt, finalize_by_type, BenchSummary, MetricAccumulator};
use report::{run_merge_receipts, write_summary_outputs};

#[derive(Debug, Parser)]
#[command(name = "bench_longmemeval", about = "LongMemEval retrieval benchmark")]
pub(crate) struct Args {
    #[arg(long)]
    pub(crate) dataset: Option<PathBuf>,

    #[arg(long, num_args = 1..)]
    pub(crate) merge_receipts: Vec<PathBuf>,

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

    #[arg(long, default_value_t = 10)]
    pub(crate) progress_every: usize,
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

    let started = Instant::now();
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

    let embedder = build_embedder(&args)?;
    let use_embeddings = embedder.model_name() != "none";
    let mut cache = EmbedCache::open(args.embed_cache.as_deref())?;

    let mut receipt_writer = match args.receipts_out {
        Some(ref path) => {
            ensure_parent_dir(path)?;
            Some(BufWriter::new(File::create(path)?))
        }
        None => None,
    };

    let mut all_acc = MetricAccumulator::default();
    let mut answerable_acc = MetricAccumulator::default();
    let mut abstention_acc = MetricAccumulator::default();
    let mut by_type_acc: BTreeMap<String, MetricAccumulator> = BTreeMap::new();

    let total = cases.len();
    eprintln!(
        "Starting LongMemEval retrieval benchmark: cases={total}, shard={}/{}, provider={}, model={}, sleep={}",
        args.shard_index,
        args.shard_count,
        args.embed_provider,
        embedder.model_name(),
        args.sleep
    );

    for (idx, case) in cases.iter().enumerate() {
        let (receipt, scores) =
            evaluate_case(case, &args, embedder.as_ref(), use_embeddings, &mut cache)?;

        accumulate_receipt(
            &receipt,
            scores,
            &mut all_acc,
            &mut answerable_acc,
            &mut abstention_acc,
            &mut by_type_acc,
        );

        if let Some(ref mut writer) = receipt_writer {
            writeln!(writer, "{}", serde_json::to_string(&receipt)?)?;
        }

        let done = idx + 1;
        if args.progress_every > 0 && (done % args.progress_every == 0 || done == total) {
            let interim = all_acc.finalize();
            eprintln!(
                "[shard {}/{} {done}/{total}] cov@5={:.1}% any@5={:.1}% strict@5={:.1}% cov@10={:.1}% ndcg@5={:.3} cache_hit={}/{} elapsed={:.1}s",
                args.shard_index,
                args.shard_count,
                interim.coverage_5 * 100.0,
                interim.recall_any_5 * 100.0,
                interim.strict_all_5 * 100.0,
                interim.coverage_10 * 100.0,
                interim.ndcg_5,
                cache.hits,
                cache.hits + cache.misses,
                started.elapsed().as_secs_f64()
            );
        }
    }

    if let Some(ref mut writer) = receipt_writer {
        writer.flush()?;
    }

    let summary = BenchSummary {
        benchmark: "LongMemEval".to_string(),
        evaluation_type: "retrieval_only".to_string(),
        dataset: dataset_path.display().to_string(),
        embed_provider: args.embed_provider.clone(),
        embed_model: embedder.model_name().to_string(),
        embed_dims: args.embed_dims,
        sleep_enabled: args.sleep,
        top_k: args.top_k,
        total_cases: total,
        elapsed_secs: started.elapsed().as_secs_f64(),
        embed_cache_hits: cache.hits,
        embed_cache_misses: cache.misses,
        all_cases: all_acc.finalize(),
        answerable_cases: answerable_acc.finalize(),
        abstention_cases: abstention_acc.finalize(),
        by_question_type: finalize_by_type(by_type_acc),
    };

    write_summary_outputs(&args, &summary)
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
