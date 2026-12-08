use std::collections::{BTreeMap, HashSet};
use std::sync::Mutex;

use eling::core::domain::{CandidateKind, RecallResult, ScoredCandidate, VerificationStatus};
use eling::core::error::Result;
use eling::retrieval::render_context_blocks;

use crate::dataset::{parse_longmem_date, truncate_utf8, LongMemCase, LongMemTurn};
use crate::evaluate::{evaluate_replay_case, QaRunner};
use crate::llm_client::{
    backoff_ms_for_status, normalize_thinking_level, parse_retry_after_ms, ChatClient,
    ChatClientConfig, ChatCompletion, ChatProvider, HttpChatClient, TokenUsage,
};
use crate::metrics::{
    accumulate_receipt, finalize_by_type, score_retrieval, BenchSummary, CaseReceipt,
    MetricAccumulator, QaSummaryConfig,
};
use crate::qa::{
    build_judge_prompt, build_recall_from_receipt, parse_judge_verdict, slice_recall_for_qa,
};
use crate::report::render_markdown_summary;
use crate::resolve_max_tokens;

struct MockChatClient {
    responses: Mutex<Vec<String>>,
}

impl MockChatClient {
    fn new(responses: Vec<&str>) -> Self {
        Self {
            responses: Mutex::new(responses.into_iter().rev().map(str::to_string).collect()),
        }
    }
}

impl ChatClient for MockChatClient {
    fn complete(&self, _system_prompt: &str, _user_prompt: &str) -> Result<ChatCompletion> {
        let content = self
            .responses
            .lock()
            .expect("mock lock")
            .pop()
            .unwrap_or_default();
        Ok(ChatCompletion {
            content,
            usage: TokenUsage {
                prompt_tokens: 120,
                completion_tokens: 15,
                total_tokens: 135,
            },
            latency_ms: 42,
        })
    }
}

fn make_candidate(id: &str, occurred_at: &str, score: f64, content: &str) -> ScoredCandidate {
    ScoredCandidate {
        id: id.to_string(),
        kind: CandidateKind::RawEvent,
        item_type: None,
        status: None,
        author_id: Some("session".to_string()),
        scope_uri: None,
        content: content.to_string(),
        occurred_at: occurred_at.to_string(),
        score,
        verification_status: VerificationStatus::Unverified,
        source_event_ids: Vec::new(),
        supersedes_id: None,
    }
}

fn make_case(question_id: &str, question_type: &str, answer: &str) -> LongMemCase {
    LongMemCase {
        question_id: question_id.to_string(),
        question_type: question_type.to_string(),
        question: "What did I buy?".to_string(),
        question_date: "2023/05/01 (Mon) 10:00".to_string(),
        haystack_dates: vec![
            "2023/04/10 (Mon) 14:47".to_string(),
            "2023/04/12 (Wed) 09:00".to_string(),
        ],
        haystack_session_ids: vec!["s1".to_string(), "s2".to_string()],
        haystack_sessions: vec![
            vec![LongMemTurn {
                role: "user".to_string(),
                content: "I bought a red bike.".to_string(),
            }],
            vec![LongMemTurn {
                role: "user".to_string(),
                content: "I went running.".to_string(),
            }],
        ],
        answer_session_ids: vec!["s1".to_string()],
        answer: answer.to_string(),
    }
}

fn make_receipt(
    question_id: &str,
    question_type: &str,
    is_abstention: bool,
    gold_count: usize,
) -> CaseReceipt {
    CaseReceipt {
        question_id: question_id.to_string(),
        question_type: question_type.to_string(),
        is_abstention,
        gold_session_count: gold_count,
        haystack_session_count: 2,
        answer_session_ids: if gold_count > 0 {
            vec!["s1".to_string()]
        } else {
            Vec::new()
        },
        top10_session_ids: vec!["s2".to_string(), "s1".to_string()],
        recall_any_5: if gold_count > 0 { 1.0 } else { 0.0 },
        strict_all_5: if gold_count > 0 { 1.0 } else { 0.0 },
        coverage_5: if gold_count > 0 { 1.0 } else { 0.0 },
        ndcg_5: if gold_count > 0 { 0.63 } else { 0.0 },
        recall_any_10: if gold_count > 0 { 1.0 } else { 0.0 },
        strict_all_10: if gold_count > 0 { 1.0 } else { 0.0 },
        coverage_10: if gold_count > 0 { 1.0 } else { 0.0 },
        ndcg_10: if gold_count > 0 { 0.63 } else { 0.0 },
        strict_all_50: if gold_count > 0 { 1.0 } else { 0.0 },
        missed_any_50: false,
        missed_all_50: false,
        latency_ms: 10,
        qa: None,
    }
}

#[test]
fn parses_longmem_dates_to_iso8601() {
    assert_eq!(
        parse_longmem_date("2023/04/10 (Mon) 14:47", "00"),
        Some("2023-04-10T14:47:00Z".to_string())
    );
    assert_eq!(
        parse_longmem_date("2023/04/10 (Mon) 23:07", "59"),
        Some("2023-04-10T23:07:59Z".to_string())
    );
    assert_eq!(parse_longmem_date("invalid", "00"), None);
}

#[test]
fn truncates_utf8_on_char_boundary() {
    assert_eq!(truncate_utf8("halo dunia", 4), "halo");
    assert_eq!(truncate_utf8("αβγδ", 2), "αβ");
    assert_eq!(truncate_utf8("short", 20), "short");
}

#[test]
fn scores_multi_session_retrieval_metrics_correctly() {
    let ranked = vec![
        "s1".to_string(),
        "s2".to_string(),
        "s3".to_string(),
        "s4".to_string(),
        "s5".to_string(),
        "s6".to_string(),
    ];
    let gold: HashSet<&str> = ["s2", "s6"].into_iter().collect();
    let scores = score_retrieval(&ranked, &gold);

    assert!((scores.recall_any_5 - 1.0).abs() < 1e-9);
    assert!((scores.strict_all_5 - 0.0).abs() < 1e-9);
    assert!((scores.coverage_5 - 0.5).abs() < 1e-9);
    assert!((scores.strict_all_10 - 1.0).abs() < 1e-9);
    assert!(!scores.missed_any_50);
    assert!(!scores.missed_all_50);
    assert!(scores.ndcg_5 > 0.35 && scores.ndcg_5 < 0.45);
}

#[test]
fn deserializes_flexible_answer_types() {
    let payload = r#"[
        {"question_id":"q1","question_type":"single-session-user","question":"q","question_date":"2023/01/01 (Sun) 00:00","haystack_dates":[],"haystack_session_ids":[],"haystack_sessions":[],"answer_session_ids":[],"answer":"text answer"},
        {"question_id":"q2","question_type":"temporal-reasoning","question":"q","question_date":"2023/01/01 (Sun) 00:00","haystack_dates":[],"haystack_session_ids":[],"haystack_sessions":[],"answer_session_ids":[],"answer":42},
        {"question_id":"q3","question_type":"single-session-user","question":"q","question_date":"2023/01/01 (Sun) 00:00","haystack_dates":[],"haystack_session_ids":[],"haystack_sessions":[],"answer_session_ids":[],"answer":true},
        {"question_id":"q4","question_type":"single-session-user","question":"q","question_date":"2023/01/01 (Sun) 00:00","haystack_dates":[],"haystack_session_ids":[],"haystack_sessions":[],"answer_session_ids":[],"answer":null},
        {"question_id":"q5","question_type":"single-session-user","question":"q","question_date":"2023/01/01 (Sun) 00:00","haystack_dates":[],"haystack_session_ids":[],"haystack_sessions":[],"answer_session_ids":[]}
    ]"#;
    let cases: Vec<LongMemCase> = serde_json::from_str(payload).expect("valid json");
    assert_eq!(cases[0].answer, "text answer");
    assert_eq!(cases[1].answer, "42");
    assert_eq!(cases[2].answer, "true");
    assert_eq!(cases[3].answer, "");
    assert_eq!(cases[4].answer, "");
}

#[test]
fn slices_recall_by_score_resorts_chronologically_and_respects_budget() {
    let recalled = RecallResult {
        standing_rules: Vec::new(),
        raw_evidence: vec![
            make_candidate("c_old_mid", "2023-01-01T00:00:00Z", 0.5, &"a".repeat(200)),
            make_candidate("c_new_high", "2023-03-01T00:00:00Z", 0.9, &"b".repeat(200)),
            make_candidate("c_mid_low", "2023-02-01T00:00:00Z", 0.2, &"c".repeat(200)),
        ],
        distilled_notes: Vec::new(),
        contested_items: Vec::new(),
        recent_turns: Vec::new(),
        new_injected_ids: Vec::new(),
    };

    let top2 = slice_recall_for_qa(&recalled, 2, 0);
    assert_eq!(top2.raw_evidence.len(), 2);
    assert_eq!(top2.raw_evidence[0].id, "c_old_mid");
    assert_eq!(top2.raw_evidence[1].id, "c_new_high");

    let budgeted = slice_recall_for_qa(&recalled, 3, 600);
    assert_eq!(budgeted.raw_evidence.len(), 1);
    assert_eq!(budgeted.raw_evidence[0].id, "c_new_high");
    let rendered = render_context_blocks(&budgeted, true);
    assert!(rendered.contains("[VERIFICATION & ABSTENTION GUARDRAIL]"));
}

#[test]
fn builds_recall_from_receipt_and_rejects_top_k_over_10() {
    let case = make_case("q1", "single-session-user", "a red bike");
    let receipt = make_receipt("q1", "single-session-user", false, 1);

    let err = build_recall_from_receipt(&case, &receipt, 11, 0).unwrap_err();
    assert!(err.to_string().contains("<= 10"));

    let ok = build_recall_from_receipt(&case, &receipt, 2, 0).expect("valid replay recall");
    assert_eq!(ok.raw_evidence.len(), 2);
    assert_eq!(ok.raw_evidence[0].id, "s1");
    assert_eq!(ok.raw_evidence[1].id, "s2");
    assert!(ok.raw_evidence[0].score < ok.raw_evidence[1].score);
}

#[test]
fn builds_all_five_judge_prompt_branches() {
    let p_abs = build_judge_prompt("single-session-user", true, "q", "exp", "hyp");
    assert!(p_abs.contains("unanswerable"));
    assert!(p_abs.contains("Explanation: exp"));

    let p_temp = build_judge_prompt("temporal-reasoning", false, "q", "18 days", "19 days");
    assert!(p_temp.contains("off-by-one"));

    let p_upd = build_judge_prompt("knowledge-update", false, "q", "blue", "now blue");
    assert!(p_upd.contains("updated answer"));

    let p_pref = build_judge_prompt("single-session-preference", false, "q", "likes tea", "tea");
    assert!(p_pref.contains("Rubric: likes tea"));

    let p_std = build_judge_prompt("multi-session", false, "q", "2 items", "2 items");
    assert!(p_std.contains("Correct Answer: 2 items"));
    assert!(!p_std.contains("off-by-one"));
    assert!(!p_std.contains("updated answer"));
}

#[test]
fn parses_judge_verdicts_robustly() {
    assert_eq!(parse_judge_verdict("yes"), Some(true));
    assert_eq!(parse_judge_verdict("  **Yes.** "), Some(true));
    assert_eq!(parse_judge_verdict("No."), Some(false));
    assert_eq!(parse_judge_verdict("The answer is yes."), Some(true));
    assert_eq!(parse_judge_verdict("I think no"), Some(false));
    assert_eq!(parse_judge_verdict("Maybe yes or no"), None);
    assert_eq!(parse_judge_verdict(""), None);
}

#[test]
fn replay_and_metrics_accumulate_abstention_with_zero_gold_sessions() {
    let ans_client = MockChatClient::new(vec![
        "You bought a red bike.",
        "I do not have that information in memory.",
    ]);
    let judge_client = MockChatClient::new(vec!["yes", "yes"]);
    let runner = QaRunner {
        answerer: &ans_client,
        judge: &judge_client,
        qa_top_k: 2,
        qa_max_context_chars: 0,
        delay_ms: 0,
    };

    let c1 = make_case("q1", "single-session-user", "red bike");
    let r1 = make_receipt("q1", "single-session-user", false, 1);
    let out1 = evaluate_replay_case(&c1, &r1, &runner).expect("replay answerable");

    let c2 = make_case("q2_abs", "single-session-user", "No mention of car");
    let r2 = make_receipt("q2_abs", "single-session-user", true, 0);
    let out2 = evaluate_replay_case(&c2, &r2, &runner).expect("replay abstention");

    let mut all_acc = MetricAccumulator::default();
    let mut answerable_acc = MetricAccumulator::default();
    let mut abstention_acc = MetricAccumulator::default();
    let mut by_type_acc = BTreeMap::new();

    accumulate_receipt(
        &out1,
        out1.to_scores(),
        &mut all_acc,
        &mut answerable_acc,
        &mut abstention_acc,
        &mut by_type_acc,
    );
    accumulate_receipt(
        &out2,
        out2.to_scores(),
        &mut all_acc,
        &mut answerable_acc,
        &mut abstention_acc,
        &mut by_type_acc,
    );

    let all = all_acc.finalize();
    let abs = abstention_acc.finalize();
    let by_type = finalize_by_type(by_type_acc);

    assert_eq!(all.count, 1);
    assert_eq!(all.qa_evaluated, 2);
    assert_eq!(all.qa_correct, 2);
    assert!((all.qa_accuracy.unwrap() - 1.0).abs() < 1e-9);
    assert_eq!(abs.count, 0);
    assert_eq!(abs.qa_evaluated, 1);
    assert_eq!(abs.qa_correct, 1);
    assert_eq!(by_type.get("single-session-user").unwrap().qa_evaluated, 1);
}

#[test]
fn deserializes_legacy_receipt_jsonl_without_qa_field() {
    let legacy = r#"{"question_id":"e47becba","question_type":"single-session-user","is_abstention":false,"gold_session_count":1,"haystack_session_count":53,"answer_session_ids":["answer_280352e9"],"top10_session_ids":["answer_280352e9"],"recall_any_5":1.0,"strict_all_5":1.0,"coverage_5":1.0,"ndcg_5":1.0,"recall_any_10":1.0,"strict_all_10":1.0,"coverage_10":1.0,"ndcg_10":1.0,"strict_all_50":1.0,"missed_any_50":false,"missed_all_50":false,"latency_ms":181}"#;
    let parsed: CaseReceipt = serde_json::from_str(legacy).expect("legacy receipt parses");
    assert!(parsed.qa.is_none());
    assert_eq!(parsed.question_id, "e47becba");
}

#[test]
fn renders_e2e_and_retrieval_markdown_summaries() {
    let mut acc = MetricAccumulator::default();
    let mut r = make_receipt("q1", "single-session-user", false, 1);
    r.qa = Some(crate::metrics::QaReceipt {
        qa_top_k: 10,
        context_chars: 500,
        gold_answer: "bike".to_string(),
        hypothesis: "bike".to_string(),
        judge_correct: Some(true),
        judge_raw: "yes".to_string(),
        answer_latency_ms: 50,
        judge_latency_ms: 20,
        answer_prompt_tokens: 100,
        answer_completion_tokens: 10,
        judge_prompt_tokens: 80,
        judge_completion_tokens: 2,
    });
    acc.add_retrieval(r.to_scores());
    acc.add_qa(r.qa.as_ref().unwrap());

    let e2e_summary = BenchSummary {
        benchmark: "LongMemEval".to_string(),
        evaluation_type: "e2e_qa".to_string(),
        dataset: "data.json".to_string(),
        embed_provider: "none".to_string(),
        embed_model: "none".to_string(),
        embed_dims: None,
        sleep_enabled: false,
        facets_enabled: true,
        top_k: 50,
        total_cases: 1,
        elapsed_secs: 1.0,
        embed_cache_hits: 0,
        embed_cache_misses: 0,
        qa_config: Some(QaSummaryConfig {
            mode: "inline_e2e".to_string(),
            qa_top_k: 10,
            qa_max_context_chars: 0,
            answer_provider: "openai-compatible".to_string(),
            answer_model: "gpt-4o-mini".to_string(),
            answer_temperature: 0.0,
            answer_max_tokens: Some(512),
            answer_thinking_level: None,
            judge_provider: "openai-compatible".to_string(),
            judge_model: "gpt-4o-2024-08-06".to_string(),
            judge_max_tokens: Some(32),
            judge_thinking_level: None,
        }),
        all_cases: acc.finalize(),
        answerable_cases: acc.finalize(),
        abstention_cases: MetricAccumulator::default().finalize(),
        by_question_type: BTreeMap::new(),
    };

    let md = render_markdown_summary(&e2e_summary);
    assert!(md.contains("LongMemEval End-to-End QA Benchmark"));
    assert!(md.contains("| Question type | n | QA Acc | R@5 (cov@5) | R@10 (cov@10) | all@5 | all@10 | Avg Prompt Tok |"));

    let mut ret_acc = MetricAccumulator::default();
    ret_acc.add_retrieval(r.to_scores());
    let ret_summary = BenchSummary {
        evaluation_type: "retrieval_only".to_string(),
        qa_config: None,
        all_cases: ret_acc.finalize(),
        answerable_cases: ret_acc.finalize(),
        ..e2e_summary
    };
    let ret_md = render_markdown_summary(&ret_summary);
    assert!(ret_md.contains("LongMemEval Retrieval-Only Benchmark"));
    assert!(!ret_md.contains("QA Acc"));
}

#[test]
fn normalizes_thinking_levels_and_resolves_provider_max_tokens() {
    assert_eq!(normalize_thinking_level(None).unwrap(), None);
    assert_eq!(normalize_thinking_level(Some("")).unwrap(), None);
    assert_eq!(normalize_thinking_level(Some("default")).unwrap(), None);
    assert_eq!(
        normalize_thinking_level(Some("none")).unwrap().as_deref(),
        Some("none")
    );
    assert_eq!(
        normalize_thinking_level(Some("low")).unwrap().as_deref(),
        Some("low")
    );
    assert_eq!(
        normalize_thinking_level(Some(" HIGH ")).unwrap().as_deref(),
        Some("high")
    );
    assert_eq!(
        normalize_thinking_level(Some("xhigh")).unwrap().as_deref(),
        Some("xhigh")
    );
    assert_eq!(
        normalize_thinking_level(Some("max")).unwrap().as_deref(),
        Some("max")
    );
    assert!(normalize_thinking_level(Some("ultra")).is_err());

    assert_eq!(
        resolve_max_tokens(None, ChatProvider::OpenAiCompatible, false, false),
        Some(512)
    );
    assert_eq!(
        resolve_max_tokens(None, ChatProvider::OpenAiCompatible, true, false),
        Some(32)
    );
    assert_eq!(
        resolve_max_tokens(None, ChatProvider::OpenAiCompatible, false, true),
        Some(4096)
    );
    assert_eq!(
        resolve_max_tokens(None, ChatProvider::OpenAiCompatible, true, true),
        Some(1024)
    );
    assert_eq!(
        resolve_max_tokens(None, ChatProvider::Gemini, false, false),
        Some(4096)
    );
    assert_eq!(
        resolve_max_tokens(None, ChatProvider::Gemini, true, false),
        Some(1024)
    );
    assert_eq!(
        resolve_max_tokens(Some(0), ChatProvider::Gemini, true, true),
        None
    );
    assert_eq!(
        resolve_max_tokens(Some(2048), ChatProvider::Gemini, true, true),
        Some(2048)
    );
}

#[test]
fn serializes_gemini_thinking_config_only_when_set() {
    let base_cfg = ChatClientConfig {
        provider: ChatProvider::Gemini,
        base_url: ChatProvider::Gemini.default_base_url().to_string(),
        model: "gemini-4-hydrogen".to_string(),
        api_key: Some("test-key".to_string()),
        timeout_ms: 10_000,
        temperature: 0.0,
        max_tokens: Some(4096),
        thinking_level: None,
        max_retries: 0,
    };
    let without_thinking = HttpChatClient::new(base_cfg.clone());
    let json_no_think =
        serde_json::to_value(without_thinking.build_gemini_request("sys", "usr")).unwrap();
    assert!(json_no_think["generationConfig"]
        .get("thinkingConfig")
        .is_none());
    assert_eq!(json_no_think["generationConfig"]["maxOutputTokens"], 4096);

    let with_thinking = HttpChatClient::new(ChatClientConfig {
        thinking_level: Some("low".to_string()),
        ..base_cfg
    });
    let json_think =
        serde_json::to_value(with_thinking.build_gemini_request("sys", "usr")).unwrap();
    assert_eq!(
        json_think["generationConfig"]["thinkingConfig"]["thinkingLevel"],
        "low"
    );
}

#[test]
fn serializes_openai_reasoning_effort_only_when_set() {
    let base_cfg = ChatClientConfig {
        provider: ChatProvider::OpenAiCompatible,
        base_url: "https://oni.lio.id/v1".to_string(),
        model: "deepseek-v4.1-flash-eoy-holiday".to_string(),
        api_key: Some("test-key".to_string()),
        timeout_ms: 10_000,
        temperature: 0.0,
        max_tokens: None,
        thinking_level: None,
        max_retries: 0,
    };
    let without_effort = HttpChatClient::new(base_cfg.clone());
    let json_no_effort =
        serde_json::to_value(without_effort.build_openai_request("sys", "usr")).unwrap();
    assert!(json_no_effort.get("reasoning_effort").is_none());
    assert!(json_no_effort.get("max_tokens").is_none());

    let with_effort = HttpChatClient::new(ChatClientConfig {
        thinking_level: Some("medium".to_string()),
        ..base_cfg
    });
    let json_effort = serde_json::to_value(with_effort.build_openai_request("sys", "usr")).unwrap();
    assert_eq!(json_effort["reasoning_effort"], "medium");
}

#[test]
fn parses_retry_after_and_computes_429_backoff() {
    assert_eq!(parse_retry_after_ms(None), None);
    assert_eq!(parse_retry_after_ms(Some("")), None);
    assert_eq!(parse_retry_after_ms(Some("invalid")), None);
    assert_eq!(parse_retry_after_ms(Some("5")), Some(5_000));
    assert_eq!(parse_retry_after_ms(Some("1.5")), Some(1_500));
    assert_eq!(parse_retry_after_ms(Some("0")), Some(500));
    assert_eq!(parse_retry_after_ms(Some("999")), Some(120_000));

    assert_eq!(backoff_ms_for_status(Some(429), 0, Some(5_000), 250), 5_250);
    assert_eq!(backoff_ms_for_status(Some(429), 0, None, 200), 2_200);
    assert_eq!(backoff_ms_for_status(Some(429), 5, None, 0), 60_000);
    assert_eq!(backoff_ms_for_status(Some(503), 5, None, 250), 30_250);
}
