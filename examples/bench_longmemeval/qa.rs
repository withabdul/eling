use std::cmp::Ordering;
use std::collections::HashMap;
use std::time::Duration;

use eling::core::domain::{
    CandidateKind, RecallResult, ScopeUri, ScoredCandidate, VerificationStatus,
};
use eling::core::error::{ElingError, Result};
use eling::retrieval::{
    focus_recall_result, render_context_blocks, ContextFocusConfig, DEFAULT_MAX_ASSISTANT_TURNS,
    DEFAULT_MIN_DIALOGUE_CHARS,
};

use crate::dataset::{format_session_content, parse_longmem_date, LongMemCase};
use crate::llm_client::ChatClient;
use crate::metrics::{CaseReceipt, QaReceipt};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum QaFocusMode {
    #[default]
    Off,
    Focused,
}

impl QaFocusMode {
    pub(crate) fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "full" => Ok(Self::Off),
            "focused" | "on" | "dialogue" => Ok(Self::Focused),
            other => Err(ElingError::InvalidInput(format!(
                "unsupported qa_focus_mode: {other} (expected 'off' or 'focused')"
            ))),
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Focused => "focused",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct QaContextOptions {
    pub(crate) qa_top_k: usize,
    pub(crate) qa_max_context_chars: usize,
    pub(crate) focus_mode: QaFocusMode,
    pub(crate) max_assistant_turns: usize,
}

impl Default for QaContextOptions {
    fn default() -> Self {
        Self {
            qa_top_k: 10,
            qa_max_context_chars: 0,
            focus_mode: QaFocusMode::Off,
            max_assistant_turns: DEFAULT_MAX_ASSISTANT_TURNS,
        }
    }
}

#[cfg(test)]
pub(crate) fn slice_recall_for_qa(
    recalled: &RecallResult,
    qa_top_k: usize,
    max_context_chars: usize,
) -> RecallResult {
    prepare_qa_context(
        "",
        recalled,
        QaContextOptions {
            qa_top_k,
            qa_max_context_chars: max_context_chars,
            focus_mode: QaFocusMode::Off,
            max_assistant_turns: DEFAULT_MAX_ASSISTANT_TURNS,
        },
    )
}

pub(crate) fn prepare_qa_context(
    query: &str,
    recalled: &RecallResult,
    opts: QaContextOptions,
) -> RecallResult {
    let mut combined: Vec<(bool, ScoredCandidate)> = recalled
        .raw_evidence
        .iter()
        .cloned()
        .map(|c| (true, c))
        .chain(recalled.distilled_notes.iter().cloned().map(|c| (false, c)))
        .collect();

    combined.sort_by(|a, b| b.1.score.total_cmp(&a.1.score));
    combined.truncate(opts.qa_top_k);

    let mut raw_evidence = Vec::new();
    let mut distilled_notes = Vec::new();
    for (is_raw, cand) in combined {
        if is_raw {
            raw_evidence.push(cand);
        } else {
            distilled_notes.push(cand);
        }
    }

    raw_evidence.sort_by(|a, b| a.occurred_at.cmp(&b.occurred_at));
    distilled_notes.sort_by(|a, b| a.occurred_at.cmp(&b.occurred_at));

    let mut candidate_result = RecallResult {
        standing_rules: recalled.standing_rules.clone(),
        raw_evidence,
        distilled_notes,
        contested_items: recalled.contested_items.clone(),
        recent_turns: Vec::new(),
        new_injected_ids: Vec::new(),
    };

    if opts.focus_mode == QaFocusMode::Focused {
        candidate_result = focus_recall_result(
            query,
            &candidate_result,
            ContextFocusConfig {
                enabled: true,
                max_assistant_turns: opts.max_assistant_turns,
                max_context_chars: opts.qa_max_context_chars,
                min_dialogue_chars: DEFAULT_MIN_DIALOGUE_CHARS,
            },
        );
    }

    if opts.qa_max_context_chars > 0 {
        while total_evidence_count(&candidate_result) > 1
            && render_context_blocks(&candidate_result, true)
                .chars()
                .count()
                > opts.qa_max_context_chars
        {
            drop_lowest_scoring_candidate(&mut candidate_result);
        }
    }

    candidate_result
}

fn total_evidence_count(result: &RecallResult) -> usize {
    result.raw_evidence.len() + result.distilled_notes.len()
}

fn lowest_score_index(items: &[ScoredCandidate]) -> Option<(usize, f64)> {
    let mut best: Option<(usize, f64)> = None;
    for (idx, item) in items.iter().enumerate() {
        match best {
            None => best = Some((idx, item.score)),
            Some((_, min_score)) => {
                if item.score.total_cmp(&min_score) == Ordering::Less {
                    best = Some((idx, item.score));
                }
            }
        }
    }
    best
}

fn drop_lowest_scoring_candidate(result: &mut RecallResult) {
    let raw_min = lowest_score_index(&result.raw_evidence);
    let note_min = lowest_score_index(&result.distilled_notes);
    match (raw_min, note_min) {
        (Some((ri, rs)), Some((ni, ns))) => {
            if rs.total_cmp(&ns) != Ordering::Greater {
                result.raw_evidence.remove(ri);
            } else {
                result.distilled_notes.remove(ni);
            }
        }
        (Some((ri, _)), None) => {
            result.raw_evidence.remove(ri);
        }
        (None, Some((ni, _))) => {
            result.distilled_notes.remove(ni);
        }
        (None, None) => {}
    }
}

#[cfg(test)]
pub(crate) fn build_recall_from_receipt(
    case: &LongMemCase,
    receipt: &CaseReceipt,
    qa_top_k: usize,
    max_context_chars: usize,
) -> Result<RecallResult> {
    build_recall_from_receipt_with_options(
        case,
        receipt,
        QaContextOptions {
            qa_top_k,
            qa_max_context_chars: max_context_chars,
            focus_mode: QaFocusMode::Off,
            max_assistant_turns: DEFAULT_MAX_ASSISTANT_TURNS,
        },
    )
}

pub(crate) fn build_recall_from_receipt_with_options(
    case: &LongMemCase,
    receipt: &CaseReceipt,
    opts: QaContextOptions,
) -> Result<RecallResult> {
    if opts.qa_top_k > 10 {
        return Err(ElingError::InvalidInput(
            "replay mode supports --qa-top-k <= 10 because retrieval receipts store top10_session_ids; use --e2e inline mode for larger qa_top_k".to_string(),
        ));
    }

    let mut session_map: HashMap<&str, (Option<String>, String)> = HashMap::new();
    for (idx, sid) in case.haystack_session_ids.iter().enumerate() {
        let date_iso = case
            .haystack_dates
            .get(idx)
            .and_then(|raw| parse_longmem_date(raw, "00"));
        let content = case
            .haystack_sessions
            .get(idx)
            .map(|turns| format_session_content(date_iso.as_deref(), turns))
            .unwrap_or_default();
        session_map.insert(sid.as_str(), (date_iso, content));
    }

    let scope = ScopeUri::default_personal("longmemeval");
    let mut raw_evidence = Vec::new();
    for (rank, sid) in receipt
        .top10_session_ids
        .iter()
        .take(opts.qa_top_k)
        .enumerate()
    {
        let (date_iso, content) = session_map.get(sid.as_str()).cloned().unwrap_or_default();
        raw_evidence.push(ScoredCandidate {
            id: sid.clone(),
            kind: CandidateKind::RawEvent,
            item_type: None,
            status: None,
            author_id: Some("session".to_string()),
            scope_uri: Some(scope.clone()),
            content,
            occurred_at: date_iso.unwrap_or_default(),
            score: 1.0 / (rank as f64 + 1.0),
            verification_status: VerificationStatus::Unverified,
            source_event_ids: Vec::new(),
            supersedes_id: None,
        });
    }

    let recalled = RecallResult {
        standing_rules: Vec::new(),
        raw_evidence,
        distilled_notes: Vec::new(),
        contested_items: Vec::new(),
        recent_turns: Vec::new(),
        new_injected_ids: Vec::new(),
    };

    Ok(prepare_qa_context(&case.question, &recalled, opts))
}

pub(crate) fn build_answerer_prompts(
    case: &LongMemCase,
    rendered_context: &str,
) -> (String, String) {
    let system_prompt = "Answer the user's question directly and completely using the retrieved memory context and the current question date. Include all relevant specific details mentioned in the memory (such as full names, locations, dates, quantities, and preferences). Use clear conversational context when a detail is obviously implied by the discussion, prefer the most recent timestamp when facts change over time, and compute dates or durations carefully from the timestamps and current date. Only abstain—stating clearly that you do not have that information—when the requested fact is genuinely missing or contradicted by the retrieved memory.".to_string();

    let current_date =
        parse_longmem_date(&case.question_date, "59").unwrap_or_else(|| case.question_date.clone());
    let context_block = if rendered_context.trim().is_empty() {
        "[NO MEMORY EVIDENCE RETRIEVED]"
    } else {
        rendered_context
    };
    let user_prompt = format!(
        "Current Date: {current_date}\n\n{context_block}\n\nQuestion: {}",
        case.question
    );
    (system_prompt, user_prompt)
}

pub(crate) fn build_judge_prompt(
    question_type: &str,
    is_abstention: bool,
    question: &str,
    gold_answer: &str,
    hypothesis: &str,
) -> String {
    if is_abstention {
        return format!(
            "I will give you an unanswerable question, an explanation, and a response from a model. \
Please answer yes if the model correctly identifies the question as unanswerable. \
The model could say that the information is incomplete, or some other information is given but the asked information is not.\n\n\
Question: {question}\n\n\
Explanation: {gold_answer}\n\n\
Model Response: {hypothesis}\n\n\
Does the model correctly identify the question as unanswerable? Answer yes or no only."
        );
    }

    match question_type {
        "temporal-reasoning" => format!(
            "I will give you a question, a correct answer, and a response from a model. \
Please answer yes if the response contains the correct answer. Otherwise, answer no. \
If the response is equivalent to the correct answer or contains all the intermediate steps to get the correct answer, you should also answer yes. \
If the response only contains a subset of the information required by the answer, answer no. \
In addition, do not penalize off-by-one errors for the number of days. \
If the question asks for the number of days/weeks/months, etc., and the model makes off-by-one calculation errors (e.g., predicting 19 days when the answer is 18), the model's response is still correct.\n\n\
Question: {question}\n\n\
Correct Answer: {gold_answer}\n\n\
Model Response: {hypothesis}\n\n\
Is the model response correct? Answer yes or no only."
        ),
        "knowledge-update" => format!(
            "I will give you a question, a correct answer, and a response from a model. \
Please answer yes if the response contains the correct answer. Otherwise, answer no. \
If the response contains some previous information along with an updated answer, the response should be considered as correct as long as the updated answer is the required answer.\n\n\
Question: {question}\n\n\
Correct Answer: {gold_answer}\n\n\
Model Response: {hypothesis}\n\n\
Is the model response correct? Answer yes or no only."
        ),
        "single-session-preference" => format!(
            "I will give you a question, a rubric for desired personalized response, and a response from a model. \
Please answer yes if the response satisfies the desired response. Otherwise, answer no. \
The model does not need to reflect all the points in the rubric. \
The response is correct as long as it recalls and utilizes the user's personal information correctly.\n\n\
Question: {question}\n\n\
Rubric: {gold_answer}\n\n\
Model Response: {hypothesis}\n\n\
Is the model response correct? Answer yes or no only."
        ),
        _ => format!(
            "I will give you a question, a correct answer, and a response from a model. \
Please answer yes if the response contains the correct answer. Otherwise, answer no. \
If the response is equivalent to the correct answer or contains all the intermediate steps to get the correct answer, you should also answer yes. \
If the response only contains a subset of the information required by the answer, answer no.\n\n\
Question: {question}\n\n\
Correct Answer: {gold_answer}\n\n\
Model Response: {hypothesis}\n\n\
Is the model response correct? Answer yes or no only."
        ),
    }
}

pub(crate) fn parse_judge_verdict(raw: &str) -> Option<bool> {
    let lower = raw.trim().to_ascii_lowercase();
    let mut words = lower
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|w| !w.is_empty());
    let first = words.next()?;
    if first == "yes" {
        return Some(true);
    }
    if first == "no" {
        return Some(false);
    }

    let mut has_yes = false;
    let mut has_no = false;
    for word in words {
        if word == "yes" {
            has_yes = true;
        } else if word == "no" {
            has_no = true;
        }
    }
    match (has_yes, has_no) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

pub(crate) fn run_qa_on_context(
    case: &LongMemCase,
    rendered_context: &str,
    qa_top_k: usize,
    answerer: &dyn ChatClient,
    judge: &dyn ChatClient,
    delay_ms: u64,
) -> Result<QaReceipt> {
    let (ans_sys, ans_user) = build_answerer_prompts(case, rendered_context);
    let ans_comp = answerer.complete(&ans_sys, &ans_user)?;
    if delay_ms > 0 {
        std::thread::sleep(Duration::from_millis(delay_ms));
    }

    let is_abstention = case.question_id.ends_with("_abs");
    let judge_user = build_judge_prompt(
        &case.question_type,
        is_abstention,
        &case.question,
        &case.answer,
        &ans_comp.content,
    );
    let judge_comp = judge.complete(
        "You are a strict, impartial evaluation judge. Reply with yes or no only.",
        &judge_user,
    )?;
    if delay_ms > 0 {
        std::thread::sleep(Duration::from_millis(delay_ms));
    }

    let judge_correct = parse_judge_verdict(&judge_comp.content);
    Ok(QaReceipt {
        qa_top_k,
        context_chars: rendered_context.chars().count(),
        gold_answer: case.answer.clone(),
        hypothesis: ans_comp.content,
        judge_correct,
        judge_raw: judge_comp.content,
        answer_latency_ms: ans_comp.latency_ms,
        judge_latency_ms: judge_comp.latency_ms,
        answer_prompt_tokens: ans_comp.usage.prompt_tokens,
        answer_completion_tokens: ans_comp.usage.completion_tokens,
        judge_prompt_tokens: judge_comp.usage.prompt_tokens,
        judge_completion_tokens: judge_comp.usage.completion_tokens,
    })
}
