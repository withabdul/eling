mod cli;
mod dataset;
mod embed;
mod metrics;
mod runner;

#[cfg(test)]
mod tests;

use clap::Parser;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::time::Instant;

use eling::core::error::Result;

pub(crate) use cli::Args;
use cli::{build_embedder, ensure_parent_dir};
use dataset::load_locomo_samples;
use embed::EmbedCache;
use metrics::{render_markdown_summary, LocomoSummary, MetricAccumulator};
use runner::evaluate_sample;

fn main() {
    if let Err(err) = run() {
        eprintln!("bench_locomo error: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args = Args::parse();
    let started = Instant::now();
    let mut samples = load_locomo_samples(&args.dataset)?;
    if args.sample_limit > 0 && samples.len() > args.sample_limit {
        samples.truncate(args.sample_limit);
    }

    let embedder = build_embedder(&args)?;
    let use_embeddings = embedder.model_name() != "none";
    let mut cache = EmbedCache::open(args.embed_cache.as_deref())?;

    let mut writer = match args.receipts_out {
        Some(ref path) => {
            ensure_parent_dir(path)?;
            Some(BufWriter::new(File::create(path)?))
        }
        None => None,
    };

    let mut cat1_to_4 = MetricAccumulator::default();
    let mut adversarial_cat5 = MetricAccumulator::default();
    let mut all_with_evidence = MetricAccumulator::default();
    let mut by_category: BTreeMap<String, MetricAccumulator> = BTreeMap::new();
    let mut total_qa = 0usize;
    let mut skipped_no_evidence = 0usize;

    eprintln!(
        "Starting LoCoMo retrieval benchmark: samples={}, provider={}, model={}, sleep={}",
        samples.len(),
        args.embed_provider,
        embedder.model_name(),
        args.sleep
    );

    for (sample_idx, sample) in samples.iter().enumerate() {
        let receipts =
            evaluate_sample(sample, &args, embedder.as_ref(), use_embeddings, &mut cache)?;
        total_qa += sample.qa.len();
        skipped_no_evidence += sample.qa.len().saturating_sub(receipts.len());

        for receipt in &receipts {
            let scores = metrics::CaseScores {
                recall_any_5: receipt.recall_any_5,
                strict_all_5: receipt.strict_all_5,
                coverage_5: receipt.coverage_5,
                ndcg_5: receipt.ndcg_5,
                recall_any_10: receipt.recall_any_10,
                strict_all_10: receipt.strict_all_10,
                coverage_10: receipt.coverage_10,
                ndcg_10: receipt.ndcg_10,
                strict_all_50: receipt.strict_all_50,
                missed_any_50: receipt.missed_any_50,
                missed_all_50: receipt.missed_all_50,
            };
            all_with_evidence.add(scores);
            if receipt.category == 5 {
                adversarial_cat5.add(scores);
            } else {
                cat1_to_4.add(scores);
                by_category
                    .entry(receipt.category_label.clone())
                    .or_default()
                    .add(scores);
            }
            if let Some(ref mut w) = writer {
                writeln!(w, "{}", serde_json::to_string(receipt)?)?;
            }
        }

        let interim = cat1_to_4.finalize();
        eprintln!(
            "[sample {}/{} {}] cat1-4_n={} any@5={:.1}% any@10={:.1}% cov@5={:.1}% strict@5={:.1}% strict@10={:.1}% cache_hit={}/{} elapsed={:.1}s",
            sample_idx + 1,
            samples.len(),
            sample.sample_id,
            interim.count,
            interim.recall_any_5 * 100.0,
            interim.recall_any_10 * 100.0,
            interim.coverage_5 * 100.0,
            interim.strict_all_5 * 100.0,
            interim.strict_all_10 * 100.0,
            cache.hits,
            cache.hits + cache.misses,
            started.elapsed().as_secs_f64()
        );
    }

    if let Some(ref mut w) = writer {
        w.flush()?;
    }

    let summary = LocomoSummary {
        benchmark: "LoCoMo".to_string(),
        evaluation_type: "retrieval_only".to_string(),
        dataset: args.dataset.display().to_string(),
        embed_provider: args.embed_provider.clone(),
        embed_model: embedder.model_name().to_string(),
        embed_dims: args.embed_dims,
        sleep_enabled: args.sleep,
        top_k: args.top_k,
        total_samples: samples.len(),
        total_qa,
        skipped_no_evidence,
        elapsed_secs: started.elapsed().as_secs_f64(),
        embed_cache_hits: cache.hits,
        embed_cache_misses: cache.misses,
        cat1_to_4: cat1_to_4.finalize(),
        adversarial_cat5: adversarial_cat5.finalize(),
        all_with_evidence: all_with_evidence.finalize(),
        by_category: by_category
            .into_iter()
            .map(|(k, v)| (k, v.finalize()))
            .collect(),
    };

    let markdown = render_markdown_summary(&summary);
    println!("{markdown}");

    if let Some(ref path) = args.summary_json {
        ensure_parent_dir(path)?;
        fs::write(path, serde_json::to_string_pretty(&summary)?)?;
    }
    if let Some(ref path) = args.summary_md {
        ensure_parent_dir(path)?;
        fs::write(path, &markdown)?;
    }

    Ok(())
}
