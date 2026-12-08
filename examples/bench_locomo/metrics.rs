use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

use crate::dataset::format_dims_tag;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct CaseScores {
    pub(crate) recall_any_5: f64,
    pub(crate) strict_all_5: f64,
    pub(crate) coverage_5: f64,
    pub(crate) ndcg_5: f64,
    pub(crate) recall_any_10: f64,
    pub(crate) strict_all_10: f64,
    pub(crate) coverage_10: f64,
    pub(crate) ndcg_10: f64,
    pub(crate) strict_all_50: f64,
    pub(crate) missed_any_50: bool,
    pub(crate) missed_all_50: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct LocomoReceipt {
    pub(crate) question_id: String,
    pub(crate) sample_id: String,
    pub(crate) category: u8,
    pub(crate) category_label: String,
    pub(crate) gold_session_count: usize,
    pub(crate) total_session_count: usize,
    pub(crate) gold_session_ids: Vec<String>,
    pub(crate) top10_session_ids: Vec<String>,
    pub(crate) recall_any_5: f64,
    pub(crate) strict_all_5: f64,
    pub(crate) coverage_5: f64,
    pub(crate) ndcg_5: f64,
    pub(crate) recall_any_10: f64,
    pub(crate) strict_all_10: f64,
    pub(crate) coverage_10: f64,
    pub(crate) ndcg_10: f64,
    pub(crate) strict_all_50: f64,
    pub(crate) missed_any_50: bool,
    pub(crate) missed_all_50: bool,
    pub(crate) latency_ms: u128,
}

#[derive(Debug, Default)]
pub(crate) struct MetricAccumulator {
    count: usize,
    recall_any_5: f64,
    strict_all_5: f64,
    coverage_5: f64,
    ndcg_5: f64,
    recall_any_10: f64,
    strict_all_10: f64,
    coverage_10: f64,
    ndcg_10: f64,
    strict_all_50: f64,
    misses_at_50: usize,
    zero_hit_misses_at_50: usize,
}

impl MetricAccumulator {
    pub(crate) fn add(&mut self, scores: CaseScores) {
        self.count += 1;
        self.recall_any_5 += scores.recall_any_5;
        self.strict_all_5 += scores.strict_all_5;
        self.coverage_5 += scores.coverage_5;
        self.ndcg_5 += scores.ndcg_5;
        self.recall_any_10 += scores.recall_any_10;
        self.strict_all_10 += scores.strict_all_10;
        self.coverage_10 += scores.coverage_10;
        self.ndcg_10 += scores.ndcg_10;
        self.strict_all_50 += scores.strict_all_50;
        if scores.missed_any_50 {
            self.misses_at_50 += 1;
        }
        if scores.missed_all_50 {
            self.zero_hit_misses_at_50 += 1;
        }
    }

    pub(crate) fn finalize(&self) -> MetricReport {
        let denom = if self.count == 0 {
            1.0
        } else {
            self.count as f64
        };
        MetricReport {
            count: self.count,
            recall_any_5: self.recall_any_5 / denom,
            strict_all_5: self.strict_all_5 / denom,
            coverage_5: self.coverage_5 / denom,
            ndcg_5: self.ndcg_5 / denom,
            recall_any_10: self.recall_any_10 / denom,
            strict_all_10: self.strict_all_10 / denom,
            coverage_10: self.coverage_10 / denom,
            ndcg_10: self.ndcg_10 / denom,
            strict_all_50: self.strict_all_50 / denom,
            misses_at_50: self.misses_at_50,
            zero_hit_misses_at_50: self.zero_hit_misses_at_50,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct MetricReport {
    pub(crate) count: usize,
    pub(crate) recall_any_5: f64,
    pub(crate) strict_all_5: f64,
    pub(crate) coverage_5: f64,
    pub(crate) ndcg_5: f64,
    pub(crate) recall_any_10: f64,
    pub(crate) strict_all_10: f64,
    pub(crate) coverage_10: f64,
    pub(crate) ndcg_10: f64,
    pub(crate) strict_all_50: f64,
    pub(crate) misses_at_50: usize,
    pub(crate) zero_hit_misses_at_50: usize,
}

#[derive(Debug, Serialize)]
pub(crate) struct LocomoSummary {
    pub(crate) benchmark: String,
    pub(crate) evaluation_type: String,
    pub(crate) dataset: String,
    pub(crate) embed_provider: String,
    pub(crate) embed_model: String,
    pub(crate) embed_dims: Option<usize>,
    pub(crate) sleep_enabled: bool,
    pub(crate) facets_enabled: bool,
    pub(crate) top_k: usize,
    pub(crate) total_samples: usize,
    pub(crate) total_qa: usize,
    pub(crate) skipped_no_evidence: usize,
    pub(crate) elapsed_secs: f64,
    pub(crate) embed_cache_hits: usize,
    pub(crate) embed_cache_misses: usize,
    pub(crate) cat1_to_4: MetricReport,
    pub(crate) adversarial_cat5: MetricReport,
    pub(crate) all_with_evidence: MetricReport,
    pub(crate) by_category: BTreeMap<String, MetricReport>,
}

pub(crate) fn score_retrieval(ranked_sessions: &[String], gold: &HashSet<&str>) -> CaseScores {
    if gold.is_empty() {
        return CaseScores::default();
    }
    let gold_len = gold.len();
    let hits_5 = count_hits(ranked_sessions, gold, 5);
    let hits_10 = count_hits(ranked_sessions, gold, 10);
    let hits_50 = count_hits(ranked_sessions, gold, 50);

    CaseScores {
        recall_any_5: if hits_5 > 0 { 1.0 } else { 0.0 },
        strict_all_5: if hits_5 == gold_len { 1.0 } else { 0.0 },
        coverage_5: hits_5 as f64 / gold_len as f64,
        ndcg_5: ndcg_at_k(ranked_sessions, gold, 5),
        recall_any_10: if hits_10 > 0 { 1.0 } else { 0.0 },
        strict_all_10: if hits_10 == gold_len { 1.0 } else { 0.0 },
        coverage_10: hits_10 as f64 / gold_len as f64,
        ndcg_10: ndcg_at_k(ranked_sessions, gold, 10),
        strict_all_50: if hits_50 == gold_len { 1.0 } else { 0.0 },
        missed_any_50: hits_50 < gold_len,
        missed_all_50: hits_50 == 0,
    }
}

fn count_hits(ranked: &[String], gold: &HashSet<&str>, k: usize) -> usize {
    ranked
        .iter()
        .take(k)
        .filter(|sid| gold.contains(sid.as_str()))
        .count()
}

fn ndcg_at_k(ranked: &[String], gold: &HashSet<&str>, k: usize) -> f64 {
    if gold.is_empty() || k == 0 {
        return 0.0;
    }
    let mut dcg = 0.0;
    for (idx, sid) in ranked.iter().take(k).enumerate() {
        if gold.contains(sid.as_str()) {
            dcg += 1.0 / ((idx + 2) as f64).log2();
        }
    }
    let ideal_hits = gold.len().min(k);
    let mut idcg = 0.0;
    for idx in 0..ideal_hits {
        idcg += 1.0 / ((idx + 2) as f64).log2();
    }
    if idcg > 0.0 {
        dcg / idcg
    } else {
        0.0
    }
}

pub(crate) fn render_markdown_summary(summary: &LocomoSummary) -> String {
    let mut out = String::new();
    let dims_str = format_dims_tag(summary.embed_dims);
    let prov = &summary.embed_provider;
    let model = &summary.embed_model;
    let sleep = summary.sleep_enabled;
    let facets = summary.facets_enabled;
    let top_k = summary.top_k;

    let _ = writeln!(
        &mut out,
        "### LoCoMo Retrieval-Only Benchmark (`{prov}` / `{model}`)"
    );
    let _ = writeln!(&mut out);
    let _ = writeln!(
        &mut out,
        "- **Evaluation Type**: Retrieval-only (session-level, deterministic zero-LLM, blind held-out)"
    );
    let _ = writeln!(
        &mut out,
        "- **Config**: `provider={prov}`, `model={model}`, `dims={dims_str}`, `sleep={sleep}`, \
         `facets={facets}`, `top_k={top_k}`, `samples={}`, `qa_total={}`, `skipped_no_evidence={}`",
        summary.total_samples, summary.total_qa, summary.skipped_no_evidence
    );
    let _ = writeln!(
        &mut out,
        "- **Headline (Cat 1-4, n={})**: `any@5 = {:.3}`, `any@10 = {:.3}`, `cov@5 = {:.3}`, \
         `strict_all@5 = {:.3}`, `strict_all@10 = {:.3}`, `NDCG@5 = {:.3}`, `misses@50 = {}`",
        summary.cat1_to_4.count,
        summary.cat1_to_4.recall_any_5,
        summary.cat1_to_4.recall_any_10,
        summary.cat1_to_4.coverage_5,
        summary.cat1_to_4.strict_all_5,
        summary.cat1_to_4.strict_all_10,
        summary.cat1_to_4.ndcg_5,
        summary.cat1_to_4.misses_at_50
    );
    let _ = writeln!(&mut out);
    let _ = writeln!(
        &mut out,
        "| Category | n | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |"
    );
    let _ = writeln!(
        &mut out,
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|"
    );

    let ordered = ["single-hop", "multi-hop", "temporal", "open-domain"];
    for cat in ordered {
        if let Some(report) = summary.by_category.get(cat) {
            write_metric_row(&mut out, cat, report);
        }
    }
    write_metric_row(&mut out, "**Overall (Cat 1-4)**", &summary.cat1_to_4);
    if summary.adversarial_cat5.count > 0 {
        write_metric_row(
            &mut out,
            "adversarial (Cat 5, evidence)",
            &summary.adversarial_cat5,
        );
        write_metric_row(
            &mut out,
            "**Overall (all with evidence)**",
            &summary.all_with_evidence,
        );
    }
    out
}

fn write_metric_row(out: &mut String, label: &str, report: &MetricReport) {
    let _ = writeln!(
        out,
        "| {label} | {} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {} |",
        report.count,
        report.coverage_5,
        report.coverage_10,
        report.recall_any_5,
        report.recall_any_10,
        report.ndcg_5,
        report.strict_all_5,
        report.strict_all_10,
        report.misses_at_50
    );
}
