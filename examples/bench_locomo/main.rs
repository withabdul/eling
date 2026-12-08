mod dataset;
mod embed;
mod metrics;

#[cfg(test)]
mod tests;

use clap::Parser;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use eling::core::chunking::chunk_event_for_embedding;
use eling::core::domain::{
    sha256_hex, ActorRole, CandidateKind, NewEvent, RecallQuery, ScopeUri, ScoredCandidate,
    VerificationStatus,
};
use eling::core::error::{ElingError, Result};
#[cfg(feature = "local-onnx")]
use eling::http::embedder::OnnxEmbedder;
use eling::http::embedder::{
    format_embedding_gemma_titled_document, Embedder, NoopEmbedder, OllamaEmbedder, OpenAiEmbedder,
};
use eling::retrieval::HybridRetriever;
use eling::sleep::{ConsolidatorConfig, HeuristicConsolidator, SleepConsolidator};
use eling::store::MemoryStore;

use dataset::{
    category_label, format_dims_tag, format_session_content, load_locomo_samples,
    resolve_evidence_sessions, truncate_utf8, LocomoSample,
};
use embed::{populate_chunk_embeddings, ChunkEmbedTarget, EmbedCache};
use metrics::{
    render_markdown_summary, score_retrieval, LocomoReceipt, LocomoSummary, MetricAccumulator,
};

#[derive(Debug, Parser)]
#[command(
    name = "bench_locomo",
    about = "LoCoMo session-level retrieval benchmark"
)]
pub(crate) struct Args {
    #[arg(long)]
    pub(crate) dataset: PathBuf,

    #[arg(long, default_value_t = 0)]
    pub(crate) sample_limit: usize,

    #[arg(long, default_value_t = 50)]
    pub(crate) top_k: usize,

    #[arg(long, default_value = "none", env = "ELING_EMBED_PROVIDER")]
    pub(crate) embed_provider: String,

    #[arg(
        long,
        default_value = "http://127.0.0.1:8080/v1",
        env = "ELING_EMBED_URL"
    )]
    pub(crate) embed_url: String,

    #[arg(long, default_value = "embeddinggemma-2", env = "ELING_EMBED_MODEL")]
    pub(crate) embed_model: String,

    #[arg(long, env = "ELING_EMBED_API_KEY")]
    pub(crate) embed_api_key: Option<String>,

    #[arg(long, env = "ELING_EMBED_DIMS")]
    pub(crate) embed_dims: Option<usize>,

    #[arg(long, default_value_t = 120_000)]
    pub(crate) embed_timeout_ms: u64,

    #[arg(long, default_value_t = 16)]
    pub(crate) embed_batch_size: usize,

    #[arg(long, default_value_t = 12_000)]
    pub(crate) embed_batch_chars: usize,

    #[arg(long, default_value_t = 2_000)]
    pub(crate) embed_max_chars: usize,

    #[arg(long)]
    pub(crate) embed_cache: Option<PathBuf>,

    #[arg(long, default_value_t = false)]
    pub(crate) sleep: bool,

    #[arg(long, default_value_t = false)]
    pub(crate) no_facets: bool,

    #[arg(long)]
    pub(crate) receipts_out: Option<PathBuf>,

    #[arg(long)]
    pub(crate) summary_json: Option<PathBuf>,

    #[arg(long)]
    pub(crate) summary_md: Option<PathBuf>,
}

fn main() {
    if let Err(err) = run() {
        eprintln!("bench_locomo error: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args = Args::parse();
    let started = Instant::now();
    let mut samples = load_locomo_samples(&args.dataset)?;
    if args.sample_limit > 0 && samples.len() > args.sample_limit {
        samples.truncate(args.sample_limit);
    }

    let embedder = build_embedder(&args)?;
    let use_embeddings = embedder.model_name() != "none";
    let mut cache = EmbedCache::open(args.embed_cache.as_deref())?;

    let mut writer = match args.receipts_out {
        Some(ref path) => {
            ensure_parent_dir(path)?;
            Some(BufWriter::new(File::create(path)?))
        }
        None => None,
    };

    let mut cat1_to_4 = MetricAccumulator::default();
    let mut adversarial_cat5 = MetricAccumulator::default();
    let mut all_with_evidence = MetricAccumulator::default();
    let mut by_category: BTreeMap<String, MetricAccumulator> = BTreeMap::new();
    let mut total_qa = 0usize;
    let mut skipped_no_evidence = 0usize;

    eprintln!(
        "Starting LoCoMo retrieval benchmark: samples={}, provider={}, model={}, sleep={}, facets={}",
        samples.len(),
        args.embed_provider,
        embedder.model_name(),
        args.sleep,
        !args.no_facets
    );

    for (sample_idx, sample) in samples.iter().enumerate() {
        let receipts =
            evaluate_sample(sample, &args, embedder.as_ref(), use_embeddings, &mut cache)?;
        total_qa += sample.qa.len();
        skipped_no_evidence += sample.qa.len().saturating_sub(receipts.len());

        for receipt in &receipts {
            let scores = metrics::CaseScores {
                recall_any_5: receipt.recall_any_5,
                strict_all_5: receipt.strict_all_5,
                coverage_5: receipt.coverage_5,
                ndcg_5: receipt.ndcg_5,
                recall_any_10: receipt.recall_any_10,
                strict_all_10: receipt.strict_all_10,
                coverage_10: receipt.coverage_10,
                ndcg_10: receipt.ndcg_10,
                strict_all_50: receipt.strict_all_50,
                missed_any_50: receipt.missed_any_50,
                missed_all_50: receipt.missed_all_50,
            };
            all_with_evidence.add(scores);
            if receipt.category == 5 {
                adversarial_cat5.add(scores);
            } else {
                cat1_to_4.add(scores);
                by_category
                    .entry(receipt.category_label.clone())
                    .or_default()
                    .add(scores);
            }
            if let Some(ref mut w) = writer {
                writeln!(w, "{}", serde_json::to_string(receipt)?)?;
            }
        }

        let interim = cat1_to_4.finalize();
        eprintln!(
            "[sample {}/{} {}] cat1-4_n={} any@5={:.1}% any@10={:.1}% cov@5={:.1}% strict@5={:.1}% strict@10={:.1}% cache_hit={}/{} elapsed={:.1}s",
            sample_idx + 1,
            samples.len(),
            sample.sample_id,
            interim.count,
            interim.recall_any_5 * 100.0,
            interim.recall_any_10 * 100.0,
            interim.coverage_5 * 100.0,
            interim.strict_all_5 * 100.0,
            interim.strict_all_10 * 100.0,
            cache.hits,
            cache.hits + cache.misses,
            started.elapsed().as_secs_f64()
        );
    }

    if let Some(ref mut w) = writer {
        w.flush()?;
    }

    let summary = LocomoSummary {
        benchmark: "LoCoMo".to_string(),
        evaluation_type: "retrieval_only".to_string(),
        dataset: args.dataset.display().to_string(),
        embed_provider: args.embed_provider.clone(),
        embed_model: embedder.model_name().to_string(),
        embed_dims: args.embed_dims,
        sleep_enabled: args.sleep,
        facets_enabled: !args.no_facets,
        top_k: args.top_k,
        total_samples: samples.len(),
        total_qa,
        skipped_no_evidence,
        elapsed_secs: started.elapsed().as_secs_f64(),
        embed_cache_hits: cache.hits,
        embed_cache_misses: cache.misses,
        cat1_to_4: cat1_to_4.finalize(),
        adversarial_cat5: adversarial_cat5.finalize(),
        all_with_evidence: all_with_evidence.finalize(),
        by_category: by_category
            .into_iter()
            .map(|(k, v)| (k, v.finalize()))
            .collect(),
    };

    let markdown = render_markdown_summary(&summary);
    println!("{markdown}");

    if let Some(ref path) = args.summary_json {
        ensure_parent_dir(path)?;
        fs::write(path, serde_json::to_string_pretty(&summary)?)?;
    }
    if let Some(ref path) = args.summary_md {
        ensure_parent_dir(path)?;
        fs::write(path, &markdown)?;
    }

    Ok(())
}

fn evaluate_sample(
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

    let retriever = HybridRetriever::new(&store, embedder).with_facets(!args.no_facets);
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

fn build_embedder(args: &Args) -> Result<Box<dyn Embedder>> {
    match args.embed_provider.to_lowercase().as_str() {
        "none" => Ok(Box::new(NoopEmbedder)),
        "openai" | "openai-compatible" => Ok(Box::new(OpenAiEmbedder::new(
            args.embed_url.clone(),
            args.embed_model.clone(),
            args.embed_api_key.clone(),
            args.embed_dims,
            args.embed_timeout_ms,
            false,
        ))),
        "ollama" => Ok(Box::new(OllamaEmbedder::new(
            args.embed_url.clone(),
            args.embed_model.clone(),
            args.embed_dims,
            args.embed_timeout_ms,
            false,
        ))),
        "local-onnx" | "onnx" => {
            #[cfg(feature = "local-onnx")]
            {
                Ok(Box::new(OnnxEmbedder::new(args.embed_dims)?))
            }
            #[cfg(not(feature = "local-onnx"))]
            {
                Err(ElingError::InvalidInput(
                    "local-onnx requires building with --features local-onnx".to_string(),
                ))
            }
        }
        other => Err(ElingError::InvalidInput(format!(
            "unsupported embed provider: {other}"
        ))),
    }
}

fn ensure_parent_dir(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    Ok(())
}
