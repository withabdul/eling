mod llm_client;
mod qa_metrics;

use std::sync::Mutex;

use eling::core::domain::{CandidateKind, ScoredCandidate, VerificationStatus};
use eling::core::error::Result;

use crate::dataset::{LongMemCase, LongMemTurn};
use crate::llm_client::{ChatClient, ChatCompletion, TokenUsage};
use crate::metrics::CaseReceipt;

pub(super) struct MockChatClient {
    responses: Mutex<Vec<String>>,
}

impl MockChatClient {
    pub(super) fn new(responses: Vec<&str>) -> Self {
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

pub(super) fn make_candidate(
    id: &str,
    occurred_at: &str,
    score: f64,
    content: &str,
) -> ScoredCandidate {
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

pub(super) fn make_case(question_id: &str, question_type: &str, answer: &str) -> LongMemCase {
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

pub(super) fn make_receipt(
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
