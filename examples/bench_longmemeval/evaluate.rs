use std::collections::{HashMap, HashSet};
use std::time::Instant;

use eling::core::chunking::chunk_event_for_embedding;
use eling::core::domain::{
    sha256_hex, ActorRole, CandidateKind, NewEvent, RecallQuery, ScopeUri, ScoredCandidate,
    VerificationStatus,
};
use eling::core::error::Result;
use eling::http::embedder::{format_embedding_gemma_titled_document, Embedder};
use eling::retrieval::{render_context_blocks, HybridRetriever};
use eling::sleep::{ConsolidatorConfig, HeuristicConsolidator, SleepConsolidator};
use eling::store::MemoryStore;

use crate::dataset::{
    format_dims_tag, format_session_content, parse_longmem_date, truncate_utf8, LongMemCase,
};
use crate::embed_cache::{populate_chunk_embeddings, ChunkEmbedTarget, EmbedCache};
use crate::llm_client::ChatClient;
use crate::metrics::{score_retrieval, CaseReceipt, CaseScores};
use crate::qa::{
    build_recall_from_receipt_with_options, prepare_qa_context, run_qa_on_context,
    QaContextOptions, QaFocusMode,
};
use crate::Args;

pub(crate) struct QaRunner<'a> {
    pub(crate) answerer: &'a dyn ChatClient,
    pub(crate) judge: &'a dyn ChatClient,
    pub(crate) qa_top_k: usize,
    pub(crate) qa_max_context_chars: usize,
    pub(crate) qa_focus_mode: QaFocusMode,
    pub(crate) qa_max_assistant_turns: usize,
    pub(crate) delay_ms: u64,
}

impl QaRunner<'_> {
    pub(crate) fn context_options(&self) -> QaContextOptions {
        QaContextOptions {
            qa_top_k: self.qa_top_k,
            qa_max_context_chars: self.qa_max_context_chars,
            focus_mode: self.qa_focus_mode,
            max_assistant_turns: self.qa_max_assistant_turns,
        }
    }
}

pub(crate) fn evaluate_case(
    case: &LongMemCase,
    args: &Args,
    embedder: &dyn Embedder,
    use_embeddings: bool,
    cache: &mut EmbedCache,
    qa_runner: Option<&QaRunner<'_>>,
) -> Result<(CaseReceipt, CaseScores)> {
    let case_start = Instant::now();
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("longmemeval");

    let mut event_to_session: HashMap<String, String> = HashMap::new();
    let mut chunk_targets: Vec<ChunkEmbedTarget> = Vec::new();
    let dims_tag = format_dims_tag(args.embed_dims);
    let is_gemma = embedder.model_name().to_lowercase().contains("gemma");

    for (idx, turns) in case.haystack_sessions.iter().enumerate() {
        let session_id = match case.haystack_session_ids.get(idx) {
            Some(id) => id.clone(),
            None => format!("session_{idx}"),
        };
        let date_raw = case.haystack_dates.get(idx).map(String::as_str);
        let date_iso = date_raw.and_then(|raw| parse_longmem_date(raw, "00"));
        let content = format_session_content(date_iso.as_deref(), turns);
        if content.trim().is_empty() {
            continue;
        }
        let evt = store.append_event(NewEvent {
            session_id: session_id.clone(),
            scope_uri: scope.clone(),
            author_id: "session".to_string(),
            actor_role: ActorRole::User,
            content_raw: content.clone(),
            occurred_at: date_iso.clone(),
            verification_status: VerificationStatus::Unverified,
            idempotency_key: None,
        })?;
        event_to_session.insert(evt.id.clone(), session_id);

        if use_embeddings {
            let chunks = chunk_event_for_embedding(&content);
            for chunk in chunks {
                let body = truncate_utf8(&chunk.text, args.embed_max_chars);
                let payload = if is_gemma {
                    format_embedding_gemma_titled_document(&chunk.title, body)
                } else {
                    format!("{}\n{}", chunk.title, body)
                };
                let hash = sha256_hex(&payload);
                let cache_key = format!("v3c:{}:{dims_tag}:{hash}", embedder.model_name());
                chunk_targets.push(ChunkEmbedTarget {
                    event_id: evt.id.clone(),
                    chunk_index: chunk.chunk_index,
                    is_user_chunk: chunk.is_user_digest,
                    cache_key,
                    text: payload,
                });
            }
        }
    }

    if use_embeddings {
        populate_chunk_embeddings(&store, &scope, embedder, cache, &chunk_targets, args)?;
    }

    if args.sleep {
        let mut cfg = ConsolidatorConfig::new(scope.clone(), None);
        cfg.batch_limit = case.haystack_sessions.len().max(100);
        cfg.embed_batch_limit = if use_embeddings { 64 } else { 0 };
        let consolidator = SleepConsolidator::new(&store, &HeuristicConsolidator, embedder, cfg);
        consolidator.run_once(1, |_| false)?;
    }

    let mut query = RecallQuery::new(case.question.clone(), scope);
    query.limit = args.top_k;
    query.raw_slot_limit = args.top_k;
    query.recent_turns_limit = 0;
    query.reference_time = parse_longmem_date(&case.question_date, "59");

    let retriever = HybridRetriever::new(&store, embedder);
    let recalled = retriever.recall(&query)?;
    let ranked_sessions = extract_ranked_sessions(
        &recalled.raw_evidence,
        &recalled.distilled_notes,
        &recalled.contested_items,
        &event_to_session,
    );

    let gold: HashSet<&str> = case
        .answer_session_ids
        .iter()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    let scores = score_retrieval(&ranked_sessions, &gold);

    let qa = match qa_runner {
        Some(runner) => {
            let sliced = prepare_qa_context(&case.question, &recalled, runner.context_options());
            let rendered = render_context_blocks(&sliced, true);
            Some(run_qa_on_context(
                case,
                &rendered,
                runner.qa_top_k,
                runner.answerer,
                runner.judge,
                runner.delay_ms,
            )?)
        }
        None => None,
    };

    let receipt = CaseReceipt {
        question_id: case.question_id.clone(),
        question_type: case.question_type.clone(),
        is_abstention: case.question_id.ends_with("_abs"),
        gold_session_count: gold.len(),
        haystack_session_count: case.haystack_sessions.len(),
        answer_session_ids: case.answer_session_ids.clone(),
        top10_session_ids: ranked_sessions.into_iter().take(10).collect(),
        recall_any_5: scores.recall_any_5,
        strict_all_5: scores.strict_all_5,
        coverage_5: scores.coverage_5,
        ndcg_5: scores.ndcg_5,
        recall_any_10: scores.recall_any_10,
        strict_all_10: scores.strict_all_10,
        coverage_10: scores.coverage_10,
        ndcg_10: scores.ndcg_10,
        strict_all_50: scores.strict_all_50,
        missed_any_50: scores.missed_any_50,
        missed_all_50: scores.missed_all_50,
        latency_ms: case_start.elapsed().as_millis(),
        qa,
    };
    Ok((receipt, scores))
}

pub(crate) fn evaluate_replay_case(
    case: &LongMemCase,
    prior: &CaseReceipt,
    runner: &QaRunner<'_>,
) -> Result<CaseReceipt> {
    let case_start = Instant::now();
    let sliced = build_recall_from_receipt_with_options(case, prior, runner.context_options())?;
    let rendered = render_context_blocks(&sliced, true);
    let qa = run_qa_on_context(
        case,
        &rendered,
        runner.qa_top_k,
        runner.answerer,
        runner.judge,
        runner.delay_ms,
    )?;

    let mut updated = prior.clone();
    updated.qa = Some(qa);
    updated.latency_ms = prior.latency_ms + case_start.elapsed().as_millis();
    Ok(updated)
}

fn extract_ranked_sessions(
    raw_evidence: &[ScoredCandidate],
    distilled_notes: &[ScoredCandidate],
    contested_items: &[ScoredCandidate],
    event_to_session: &HashMap<String, String>,
) -> Vec<String> {
    let mut all: Vec<&ScoredCandidate> = raw_evidence
        .iter()
        .chain(distilled_notes.iter())
        .chain(contested_items.iter())
        .collect();
    all.sort_by(|a, b| b.score.total_cmp(&a.score));

    let mut ranked = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for cand in all {
        match cand.kind {
            CandidateKind::RawEvent => {
                if let Some(sid) = event_to_session.get(&cand.id) {
                    if seen.insert(sid.clone()) {
                        ranked.push(sid.clone());
                    }
                }
            }
            CandidateKind::CuratedItem => {
                for src_id in &cand.source_event_ids {
                    if let Some(sid) = event_to_session.get(src_id) {
                        if seen.insert(sid.clone()) {
                            ranked.push(sid.clone());
                        }
                    }
                }
            }
        }
    }
    ranked
}
