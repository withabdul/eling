use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};

use eling::core::error::Result;

use crate::dataset::format_dims_tag;
use crate::llm_client::{normalize_thinking_level, ChatProvider};
use crate::metrics::{
    accumulate_receipt, finalize_by_type, BenchSummary, CaseReceipt, MetricAccumulator,
    MetricReport, QaSummaryConfig,
};
use crate::qa::QaFocusMode;
use crate::{ensure_parent_dir, resolve_max_tokens, Args};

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

    let has_qa = receipts.iter().any(|r| r.qa.is_some());
    let detected_qa_top_k = receipts
        .iter()
        .find_map(|r| r.qa.as_ref().map(|q| q.qa_top_k))
        .unwrap_or(args.qa_top_k);
    let (evaluation_type, qa_config) = if has_qa {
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
        let focus_mode = QaFocusMode::parse(&args.qa_focus_mode)?;
        (
            "e2e_qa".to_string(),
            Some(QaSummaryConfig {
                mode: "merged_receipts".to_string(),
                qa_top_k: detected_qa_top_k,
                qa_max_context_chars: args.qa_max_context_chars,
                qa_focus_mode: focus_mode.as_str().to_string(),
                qa_max_assistant_turns: args.qa_max_assistant_turns,
                answer_provider: ans_provider.as_str().to_string(),
                answer_model: args.answer_model.clone(),
                answer_temperature: args.answer_temperature,
                answer_max_tokens: ans_max_tokens,
                answer_thinking_level: ans_thinking,
                judge_provider: judge_provider.as_str().to_string(),
                judge_model: args.judge_model.clone(),
                judge_max_tokens,
                judge_thinking_level: judge_thinking,
            }),
        )
    } else {
        ("retrieval_only".to_string(), None)
    };

    let summary = BenchSummary {
        benchmark: "LongMemEval".to_string(),
        evaluation_type,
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
        qa_config,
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

pub(crate) fn render_markdown_summary(summary: &BenchSummary) -> String {
    if summary.all_cases.qa_evaluated > 0 {
        return render_e2e_markdown_summary(summary);
    }
    render_retrieval_markdown_summary(summary)
}

fn render_retrieval_markdown_summary(summary: &BenchSummary) -> String {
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

fn render_e2e_markdown_summary(summary: &BenchSummary) -> String {
    let mut out = String::new();
    let dims_str = format_dims_tag(summary.embed_dims);
    let prov = &summary.embed_provider;
    let model = &summary.embed_model;
    let sleep = summary.sleep_enabled;
    let top_k = summary.top_k;
    let qa_acc = summary
        .all_cases
        .qa_accuracy
        .map(|a| format!("{:.1}%", a * 100.0))
        .unwrap_or_else(|| "-".to_string());

    let (ans_info, judge_info, qa_top_k_str, focus_str, mode_str) = match summary.qa_config {
        Some(ref cfg) => (
            format_model_with_thinking(
                &cfg.answer_provider,
                &cfg.answer_model,
                cfg.answer_thinking_level.as_deref(),
            ),
            format_model_with_thinking(
                &cfg.judge_provider,
                &cfg.judge_model,
                cfg.judge_thinking_level.as_deref(),
            ),
            cfg.qa_top_k.to_string(),
            if cfg.qa_focus_mode == "focused" {
                format!(
                    ", `qa_focus_mode=focused`, `qa_max_assistant_turns={}`",
                    cfg.qa_max_assistant_turns
                )
            } else {
                String::new()
            },
            cfg.mode.as_str(),
        ),
        None => (
            "-".to_string(),
            "-".to_string(),
            "-".to_string(),
            String::new(),
            summary.evaluation_type.as_str(),
        ),
    };

    let _ = writeln!(
        &mut out,
        "### LongMemEval End-to-End QA Benchmark (`{ans_info}`, retrieval `{prov}` / `{model}`)"
    );
    let _ = writeln!(&mut out);
    let _ = writeln!(
        &mut out,
        "- **Evaluation Type**: End-to-end QA (`{mode_str}`), judge `{judge_info}`"
    );
    let _ = writeln!(
        &mut out,
        "- **Config**: `provider={prov}`, `model={model}`, `dims={dims_str}`, `sleep={sleep}`, \
         `top_k={top_k}`, `qa_top_k={qa_top_k_str}`{focus_str}, `N={}`",
        summary.total_cases
    );
    let _ = writeln!(
        &mut out,
        "- **Headline (QA={}, Retrieval={})**: `QA Acc = {}` ({}/{}), `parse_fail = {}`, \
         `cov@5 = {:.3}`, `cov@10 = {:.3}`, `all@5 = {:.3}`, `all@10 = {:.3}`, \
         `tokens = {} in / {} out`",
        summary.all_cases.qa_evaluated,
        summary.all_cases.count,
        qa_acc,
        summary.all_cases.qa_correct,
        summary.all_cases.qa_evaluated,
        summary.all_cases.qa_parse_failures,
        summary.all_cases.coverage_5,
        summary.all_cases.coverage_10,
        summary.all_cases.strict_all_5,
        summary.all_cases.strict_all_10,
        summary.all_cases.total_prompt_tokens,
        summary.all_cases.total_completion_tokens
    );
    let _ = writeln!(&mut out);
    let _ = writeln!(
        &mut out,
        "| Question type | n | QA Acc | R@5 (cov@5) | R@10 (cov@10) | all@5 | all@10 | Avg Prompt Tok |"
    );
    let _ = writeln!(&mut out, "|---|---:|---:|---:|---:|---:|---:|---:|");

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
            write_e2e_metric_row(&mut out, qtype, report);
        }
    }
    for (qtype, report) in &summary.by_question_type {
        if !ordered_types.contains(&qtype.as_str()) {
            write_e2e_metric_row(&mut out, qtype, report);
        }
    }
    write_e2e_metric_row(
        &mut out,
        "**Overall (non-abstention)**",
        &summary.answerable_cases,
    );
    if summary.abstention_cases.count > 0 || summary.abstention_cases.qa_evaluated > 0 {
        write_e2e_metric_row(&mut out, "**Abstention**", &summary.abstention_cases);
    }
    write_e2e_metric_row(&mut out, "**Overall (full)**", &summary.all_cases);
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

fn write_e2e_metric_row(out: &mut String, label: &str, r: &MetricReport) {
    let n = r.qa_evaluated.max(r.count);
    let qa_acc = r
        .qa_accuracy
        .map(|a| format!("{:.1}%", a * 100.0))
        .unwrap_or_else(|| "-".to_string());
    let (cov5, cov10, all5, all10) = if r.count > 0 {
        (
            format!("{:.3}", r.coverage_5),
            format!("{:.3}", r.coverage_10),
            format!("{:.3}", r.strict_all_5),
            format!("{:.3}", r.strict_all_10),
        )
    } else {
        (
            "-".to_string(),
            "-".to_string(),
            "-".to_string(),
            "-".to_string(),
        )
    };
    let avg_tok = r
        .mean_answer_prompt_tokens
        .map(|t| format!("{t:.0}"))
        .unwrap_or_else(|| "-".to_string());

    let _ = writeln!(
        out,
        "| {label} | {n} | {qa_acc} | {cov5} | {cov10} | {all5} | {all10} | {avg_tok} |"
    );
}

fn format_model_with_thinking(provider: &str, model: &str, thinking: Option<&str>) -> String {
    match thinking {
        Some(lvl) => format!("{provider}/{model} (thinking={lvl})"),
        None => format!("{provider}/{model}"),
    }
}
