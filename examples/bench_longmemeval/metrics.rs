use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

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

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct CaseReceipt {
    pub(crate) question_id: String,
    pub(crate) question_type: String,
    pub(crate) is_abstention: bool,
    pub(crate) gold_session_count: usize,
    pub(crate) haystack_session_count: usize,
    pub(crate) answer_session_ids: Vec<String>,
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

impl CaseReceipt {
    pub(crate) fn to_scores(&self) -> CaseScores {
        CaseScores {
            recall_any_5: self.recall_any_5,
            strict_all_5: self.strict_all_5,
            coverage_5: self.coverage_5,
            ndcg_5: self.ndcg_5,
            recall_any_10: self.recall_any_10,
            strict_all_10: self.strict_all_10,
            coverage_10: self.coverage_10,
            ndcg_10: self.ndcg_10,
            strict_all_50: self.strict_all_50,
            missed_any_50: self.missed_any_50,
            missed_all_50: self.missed_all_50,
        }
    }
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
        if self.count == 0 {
            return MetricReport::default();
        }
        let n = self.count as f64;
        MetricReport {
            count: self.count,
            recall_any_5: self.recall_any_5 / n,
            strict_all_5: self.strict_all_5 / n,
            coverage_5: self.coverage_5 / n,
            ndcg_5: self.ndcg_5 / n,
            recall_any_10: self.recall_any_10 / n,
            strict_all_10: self.strict_all_10 / n,
            coverage_10: self.coverage_10 / n,
            ndcg_10: self.ndcg_10 / n,
            strict_all_50: self.strict_all_50 / n,
            misses_at_50: self.misses_at_50,
            zero_hit_misses_at_50: self.zero_hit_misses_at_50,
        }
    }
}

#[derive(Debug, Default, Serialize)]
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
pub(crate) struct BenchSummary {
    pub(crate) benchmark: String,
    pub(crate) evaluation_type: String,
    pub(crate) dataset: String,
    pub(crate) embed_provider: String,
    pub(crate) embed_model: String,
    pub(crate) embed_dims: Option<usize>,
    pub(crate) sleep_enabled: bool,
    pub(crate) top_k: usize,
    pub(crate) total_cases: usize,
    pub(crate) elapsed_secs: f64,
    pub(crate) embed_cache_hits: usize,
    pub(crate) embed_cache_misses: usize,
    pub(crate) all_cases: MetricReport,
    pub(crate) answerable_cases: MetricReport,
    pub(crate) abstention_cases: MetricReport,
    pub(crate) by_question_type: BTreeMap<String, MetricReport>,
}

pub(crate) fn accumulate_receipt(
    receipt: &CaseReceipt,
    scores: CaseScores,
    all_acc: &mut MetricAccumulator,
    answerable_acc: &mut MetricAccumulator,
    abstention_acc: &mut MetricAccumulator,
    by_type_acc: &mut BTreeMap<String, MetricAccumulator>,
) {
    if receipt.gold_session_count == 0 {
        return;
    }
    all_acc.add(scores);
    if receipt.is_abstention {
        abstention_acc.add(scores);
    } else {
        answerable_acc.add(scores);
        by_type_acc
            .entry(receipt.question_type.clone())
            .or_default()
            .add(scores);
    }
}

pub(crate) fn finalize_by_type(
    acc: BTreeMap<String, MetricAccumulator>,
) -> BTreeMap<String, MetricReport> {
    acc.into_iter().map(|(k, v)| (k, v.finalize())).collect()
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
