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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct QaReceipt {
    pub(crate) qa_top_k: usize,
    pub(crate) context_chars: usize,
    pub(crate) gold_answer: String,
    pub(crate) hypothesis: String,
    pub(crate) judge_correct: Option<bool>,
    pub(crate) judge_raw: String,
    pub(crate) answer_latency_ms: u128,
    pub(crate) judge_latency_ms: u128,
    pub(crate) answer_prompt_tokens: u64,
    pub(crate) answer_completion_tokens: u64,
    pub(crate) judge_prompt_tokens: u64,
    pub(crate) judge_completion_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) qa: Option<QaReceipt>,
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
    qa_evaluated: usize,
    qa_correct: usize,
    qa_parse_failures: usize,
    answer_prompt_tokens_sum: u64,
    answer_latency_ms_sum: u128,
    total_prompt_tokens: u64,
    total_completion_tokens: u64,
}

impl MetricAccumulator {
    pub(crate) fn add_retrieval(&mut self, scores: CaseScores) {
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

    pub(crate) fn add_qa(&mut self, qa: &QaReceipt) {
        self.qa_evaluated += 1;
        match qa.judge_correct {
            Some(true) => self.qa_correct += 1,
            Some(false) => {}
            None => self.qa_parse_failures += 1,
        }
        self.answer_prompt_tokens_sum += qa.answer_prompt_tokens;
        self.answer_latency_ms_sum += qa.answer_latency_ms;
        self.total_prompt_tokens += qa.answer_prompt_tokens + qa.judge_prompt_tokens;
        self.total_completion_tokens += qa.answer_completion_tokens + qa.judge_completion_tokens;
    }

    pub(crate) fn finalize(&self) -> MetricReport {
        if self.count == 0 && self.qa_evaluated == 0 {
            return MetricReport::default();
        }
        let mut report = if self.count > 0 {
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
                ..MetricReport::default()
            }
        } else {
            MetricReport::default()
        };

        if self.qa_evaluated > 0 {
            let qa_n = self.qa_evaluated as f64;
            report.qa_evaluated = self.qa_evaluated;
            report.qa_correct = self.qa_correct;
            report.qa_parse_failures = self.qa_parse_failures;
            report.qa_accuracy = Some(self.qa_correct as f64 / qa_n);
            report.mean_answer_prompt_tokens = Some(self.answer_prompt_tokens_sum as f64 / qa_n);
            report.mean_answer_latency_ms = Some(self.answer_latency_ms_sum as f64 / qa_n);
            report.total_prompt_tokens = self.total_prompt_tokens;
            report.total_completion_tokens = self.total_completion_tokens;
        }
        report
    }
}

fn is_zero_usize(v: &usize) -> bool {
    *v == 0
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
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
    #[serde(skip_serializing_if = "is_zero_usize")]
    pub(crate) qa_evaluated: usize,
    #[serde(skip_serializing_if = "is_zero_usize")]
    pub(crate) qa_correct: usize,
    #[serde(skip_serializing_if = "is_zero_usize")]
    pub(crate) qa_parse_failures: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) qa_accuracy: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) mean_answer_prompt_tokens: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) mean_answer_latency_ms: Option<f64>,
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub(crate) total_prompt_tokens: u64,
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub(crate) total_completion_tokens: u64,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct QaSummaryConfig {
    pub(crate) mode: String,
    pub(crate) qa_top_k: usize,
    pub(crate) qa_max_context_chars: usize,
    pub(crate) qa_focus_mode: String,
    pub(crate) qa_max_assistant_turns: usize,
    pub(crate) answer_provider: String,
    pub(crate) answer_model: String,
    pub(crate) answer_temperature: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) answer_max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) answer_thinking_level: Option<String>,
    pub(crate) judge_provider: String,
    pub(crate) judge_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) judge_max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) judge_thinking_level: Option<String>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) qa_config: Option<QaSummaryConfig>,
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
    if receipt.gold_session_count > 0 {
        all_acc.add_retrieval(scores);
        if receipt.is_abstention {
            abstention_acc.add_retrieval(scores);
        } else {
            answerable_acc.add_retrieval(scores);
            by_type_acc
                .entry(receipt.question_type.clone())
                .or_default()
                .add_retrieval(scores);
        }
    }

    if let Some(ref qa) = receipt.qa {
        all_acc.add_qa(qa);
        if receipt.is_abstention {
            abstention_acc.add_qa(qa);
        } else {
            answerable_acc.add_qa(qa);
            by_type_acc
                .entry(receipt.question_type.clone())
                .or_default()
                .add_qa(qa);
        }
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
