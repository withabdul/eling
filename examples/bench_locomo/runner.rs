use std::collections::{HashMap, HashSet};
use std::time::Instant;

use eling::core::chunking::chunk_event_for_embedding;
use eling::core::domain::{
    sha256_hex, ActorRole, CandidateKind, NewEvent, RecallQuery, ScopeUri, ScoredCandidate,
    VerificationStatus,
};
use eling::core::error::Result;
use eling::http::embedder::{format_embedding_gemma_titled_document, Embedder};
use eling::retrieval::HybridRetriever;
use eling::sleep::{ConsolidatorConfig, HeuristicConsolidator, SleepConsolidator};
use eling::store::MemoryStore;

use crate::cli::Args;
use crate::dataset::{
    category_label, format_dims_tag, format_session_content, resolve_evidence_sessions,
    truncate_utf8, LocomoSample,
};
use crate::embed::{populate_chunk_embeddings, ChunkEmbedTarget, EmbedCache};
use crate::metrics::{score_retrieval, LocomoReceipt};

pub(crate) fn evaluate_sample(
    sample: &LocomoSample,
    args: &Args,
    embedder: &dyn Embedder,
    use_embeddings: bool,
    cache: &mut EmbedCache,
) -> Result<Vec<LocomoReceipt>> {
    let store = MemoryStore::open_in_memory()?;
    let scope = ScopeUri::default_personal("locomo");
    let mut event_to_session: HashMap<String, String> = HashMap::new();
    let mut chunk_targets: Vec<ChunkEmbedTarget> = Vec::new();
    let dims_tag = format_dims_tag(args.embed_dims);
    let is_gemma = embedder.model_name().to_lowercase().contains("gemma");

    let mut last_session_date: Option<String> = None;

    for session in &sample.sessions {
        let content = format_session_content(session);
        if content.trim().is_empty() {
            continue;
        }
        if let Some(ref ts) = session.date_iso {
            last_session_date = Some(ts.clone());
        }
        let evt = store.append_event(NewEvent {
            session_id: session.session_id.clone(),
            scope_uri: scope.clone(),
            author_id: "session".to_string(),
            actor_role: ActorRole::User,
            content_raw: content.clone(),
            occurred_at: session.date_iso.clone(),
            verification_status: VerificationStatus::Unverified,
            idempotency_key: None,
        })?;
        event_to_session.insert(evt.id.clone(), session.session_id.clone());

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
        cfg.batch_limit = sample.sessions.len().max(100);
        cfg.embed_batch_limit = if use_embeddings { 64 } else { 0 };
        let consolidator = SleepConsolidator::new(&store, &HeuristicConsolidator, embedder, cfg);
        consolidator.run_once(1, |_| false)?;
    }

    let retriever = HybridRetriever::new(&store, embedder);
    let mut receipts = Vec::with_capacity(sample.qa.len());

    for (qa_idx, qa) in sample.qa.iter().enumerate() {
        let gold_sessions = resolve_evidence_sessions(&qa.evidence, &sample.dia_to_session);
        if gold_sessions.is_empty() {
            continue;
        }
        let case_start = Instant::now();
        let mut query = RecallQuery::new(qa.question.clone(), scope.clone());
        query.limit = args.top_k;
        query.raw_slot_limit = args.top_k;
        query.recent_turns_limit = 0;
        query.reference_time = last_session_date.clone();

        let recalled = retriever.recall(&query)?;
        let ranked_sessions = extract_ranked_sessions(
            &recalled.raw_evidence,
            &recalled.distilled_notes,
            &recalled.contested_items,
            &event_to_session,
        );

        let gold_set: HashSet<&str> = gold_sessions.iter().map(String::as_str).collect();
        let scores = score_retrieval(&ranked_sessions, &gold_set);

        receipts.push(LocomoReceipt {
            question_id: format!("{}_q{}", sample.sample_id, qa_idx),
            sample_id: sample.sample_id.clone(),
            category: qa.category,
            category_label: category_label(qa.category),
            gold_session_count: gold_set.len(),
            total_session_count: sample.sessions.len(),
            gold_session_ids: gold_sessions,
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
        });
    }

    Ok(receipts)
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
