mod cli;
mod dataset;
mod embed_cache;
mod evaluate;
mod llm_client;
mod metrics;
mod qa;
mod report;
mod runner;

#[cfg(test)]
mod tests;

use clap::Parser;

use eling::core::error::{ElingError, Result};

pub(crate) use cli::{ensure_parent_dir, resolve_max_tokens, Args};
use report::run_merge_receipts;
use runner::{load_and_slice_cases, run_inline_mode, run_replay_mode};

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
