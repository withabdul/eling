use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};

use eling::core::error::Result;

use crate::dataset::format_dims_tag;
use crate::metrics::{
    accumulate_receipt, finalize_by_type, BenchSummary, CaseReceipt, MetricAccumulator,
    MetricReport,
};
use crate::{ensure_parent_dir, Args};

pub(crate) fn run_merge_receipts(args: &Args) -> Result<()> {
    let mut receipts: Vec<CaseReceipt> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut total_latency_ms: u128 = 0;

    for path in &args.merge_receipts {
        let file = File::open(path)?;
        let reader = BufReader::new(file);
        for line in reader.lines() {
            let trimmed = line?;
            if trimmed.trim().is_empty() {
                continue;
            }
            let receipt: CaseReceipt = serde_json::from_str(&trimmed)?;
            if seen_ids.insert(receipt.question_id.clone()) {
                total_latency_ms += receipt.latency_ms;
                receipts.push(receipt);
            }
        }
    }

    let mut all_acc = MetricAccumulator::default();
    let mut answerable_acc = MetricAccumulator::default();
    let mut abstention_acc = MetricAccumulator::default();
    let mut by_type_acc: BTreeMap<String, MetricAccumulator> = BTreeMap::new();

    let mut writer = match args.receipts_out {
        Some(ref path) => {
            ensure_parent_dir(path)?;
            Some(BufWriter::new(File::create(path)?))
        }
        None => None,
    };

    for receipt in &receipts {
        accumulate_receipt(
            receipt,
            receipt.to_scores(),
            &mut all_acc,
            &mut answerable_acc,
            &mut abstention_acc,
            &mut by_type_acc,
        );
        if let Some(ref mut w) = writer {
            writeln!(w, "{}", serde_json::to_string(receipt)?)?;
        }
    }
    if let Some(ref mut w) = writer {
        w.flush()?;
    }

    let model_name = if args.embed_provider == "none" {
        "none".to_string()
    } else {
        args.embed_model.clone()
    };

    let summary = BenchSummary {
        benchmark: "LongMemEval".to_string(),
        evaluation_type: "retrieval_only".to_string(),
        dataset: args
            .dataset
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "longmemeval_s_cleaned.json".to_string()),
        embed_provider: args.embed_provider.clone(),
        embed_model: model_name,
        embed_dims: args.embed_dims,
        sleep_enabled: args.sleep,
        top_k: args.top_k,
        total_cases: receipts.len(),
        elapsed_secs: (total_latency_ms as f64) / 1000.0,
        embed_cache_hits: 0,
        embed_cache_misses: 0,
        all_cases: all_acc.finalize(),
        answerable_cases: answerable_acc.finalize(),
        abstention_cases: abstention_acc.finalize(),
        by_question_type: finalize_by_type(by_type_acc),
    };

    write_summary_outputs(args, &summary)
}

pub(crate) fn write_summary_outputs(args: &Args, summary: &BenchSummary) -> Result<()> {
    let markdown = render_markdown_summary(summary);
    println!("{markdown}");

    if let Some(ref path) = args.summary_json {
        ensure_parent_dir(path)?;
        fs::write(path, serde_json::to_string_pretty(summary)?)?;
    }
    if let Some(ref path) = args.summary_md {
        ensure_parent_dir(path)?;
        fs::write(path, &markdown)?;
    }
    Ok(())
}

fn render_markdown_summary(summary: &BenchSummary) -> String {
    let mut out = String::new();
    let dims_str = format_dims_tag(summary.embed_dims);
    let prov = &summary.embed_provider;
    let model = &summary.embed_model;
    let sleep = summary.sleep_enabled;
    let top_k = summary.top_k;

    let _ = writeln!(
        &mut out,
        "### LongMemEval Retrieval-Only Benchmark (`{prov}` / `{model}`)"
    );
    let _ = writeln!(&mut out);
    let _ = writeln!(
        &mut out,
        "- **Evaluation Type**: Retrieval-only, deterministic zero-LLM"
    );
    let _ = writeln!(
        &mut out,
        "- **Config**: `provider={prov}`, `model={model}`, `dims={dims_str}`, `sleep={sleep}`, \
         `top_k={top_k}`, `N={}`",
        summary.total_cases
    );
    let _ = writeln!(
        &mut out,
        "- **Strict-family headline (full {})**: `recall_all@5 = {:.3}`, `coverage@5 = {:.3}`, \
         `recall_all@10 = {:.3}`, `any@5 = {:.3}`, `NDCG@5 = {:.3}`, `misses@50 = {}`",
        summary.all_cases.count,
        summary.all_cases.strict_all_5,
        summary.all_cases.coverage_5,
        summary.all_cases.strict_all_10,
        summary.all_cases.recall_any_5,
        summary.all_cases.ndcg_5,
        summary.all_cases.misses_at_50
    );
    let _ = writeln!(&mut out);
    let _ = writeln!(
        &mut out,
        "| Question type | n | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | \
         all@5 | all@10 | misses@50 |"
    );
    let _ = writeln!(
        &mut out,
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|"
    );

    let ordered_types = [
        "knowledge-update",
        "single-session-assistant",
        "single-session-user",
        "single-session-preference",
        "temporal-reasoning",
        "multi-session",
    ];
    for qtype in ordered_types {
        if let Some(report) = summary.by_question_type.get(qtype) {
            write_metric_row(&mut out, qtype, report);
        }
    }
    for (qtype, report) in &summary.by_question_type {
        if !ordered_types.contains(&qtype.as_str()) {
            write_metric_row(&mut out, qtype, report);
        }
    }
    write_metric_row(
        &mut out,
        "**Overall (non-abstention)**",
        &summary.answerable_cases,
    );
    if summary.abstention_cases.count > 0 {
        write_metric_row(&mut out, "**Abstention**", &summary.abstention_cases);
    }
    write_metric_row(&mut out, "**Overall (full)**", &summary.all_cases);
    out
}

fn write_metric_row(out: &mut String, label: &str, r: &MetricReport) {
    let _ = writeln!(
        out,
        "| {label} | {} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {} |",
        r.count,
        r.coverage_5,
        r.coverage_10,
        r.recall_any_5,
        r.recall_any_10,
        r.ndcg_5,
        r.strict_all_5,
        r.strict_all_10,
        r.misses_at_50
    );
}
