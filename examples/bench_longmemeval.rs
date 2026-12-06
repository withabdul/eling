use clap::Parser;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use eling::core::chunking::chunk_event_for_embedding;
use eling::core::domain::{
    sha256_hex, CandidateKind, NewEvent, RecallQuery, ScopeUri, ScoredCandidate, VerificationStatus,
};
use eling::core::error::{ElingError, Result};
#[cfg(feature = "local-onnx")]
use eling::http::embedder::OnnxEmbedder;
use eling::http::embedder::{
    format_embedding_gemma_titled_document, Embedder, NoopEmbedder, OllamaEmbedder, OpenAiEmbedder,
};
use eling::retrieval::HybridRetriever;
use eling::sleep::{ConsolidatorConfig, HeuristicConsolidator, SleepConsolidator};
use eling::store::{ChunkVectorEntry, MemoryStore};

#[derive(Debug, Parser)]
#[command(name = "bench_longmemeval", about = "LongMemEval retrieval benchmark")]
struct Args {
    #[arg(long)]
    dataset: Option<PathBuf>,

    #[arg(long, num_args = 1..)]
    merge_receipts: Vec<PathBuf>,

    #[arg(long, default_value_t = 0)]
    limit: usize,

    #[arg(long, default_value_t = 0)]
    offset: usize,

    #[arg(long, default_value_t = 0)]
    shard_index: usize,

    #[arg(long, default_value_t = 1)]
    shard_count: usize,

    #[arg(long, default_value_t = 50)]
    top_k: usize,

    #[arg(long, default_value = "none", env = "ELING_EMBED_PROVIDER")]
    embed_provider: String,

    #[arg(
        long,
        default_value = "http://127.0.0.1:8080/v1",
        env = "ELING_EMBED_URL"
    )]
    embed_url: String,

    #[arg(long, default_value = "embeddinggemma-2", env = "ELING_EMBED_MODEL")]
    embed_model: String,

    #[arg(long, env = "ELING_EMBED_API_KEY")]
    embed_api_key: Option<String>,

    #[arg(long, env = "ELING_EMBED_DIMS")]
    embed_dims: Option<usize>,

    #[arg(long, default_value_t = 120_000)]
    embed_timeout_ms: u64,

    #[arg(long, default_value_t = 16)]
    embed_batch_size: usize,

    #[arg(long, default_value_t = 12_000)]
    embed_batch_chars: usize,

    #[arg(long, default_value_t = 2_000)]
    embed_max_chars: usize,

    #[arg(long)]
    embed_cache: Option<PathBuf>,

    #[arg(long, default_value_t = false)]
    sleep: bool,

    #[arg(long)]
    receipts_out: Option<PathBuf>,

    #[arg(long)]
    summary_json: Option<PathBuf>,

    #[arg(long)]
    summary_md: Option<PathBuf>,

    #[arg(long, default_value_t = 10)]
    progress_every: usize,
}

#[derive(Debug, Deserialize)]
struct LongMemCase {
    question_id: String,
    question_type: String,
    question: String,
    question_date: String,
    haystack_dates: Vec<String>,
    haystack_session_ids: Vec<String>,
    haystack_sessions: Vec<Vec<LongMemTurn>>,
    answer_session_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct LongMemTurn {
    role: String,
    content: String,
}

#[derive(Debug, Clone, Copy, Default)]
struct CaseScores {
    recall_any_5: f64,
    strict_all_5: f64,
    coverage_5: f64,
    ndcg_5: f64,
    recall_any_10: f64,
    strict_all_10: f64,
    coverage_10: f64,
    ndcg_10: f64,
    strict_all_50: f64,
    missed_any_50: bool,
    missed_all_50: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct CaseReceipt {
    question_id: String,
    question_type: String,
    is_abstention: bool,
    gold_session_count: usize,
    haystack_session_count: usize,
    answer_session_ids: Vec<String>,
    top10_session_ids: Vec<String>,
    recall_any_5: f64,
    strict_all_5: f64,
    coverage_5: f64,
    ndcg_5: f64,
    recall_any_10: f64,
    strict_all_10: f64,
    coverage_10: f64,
    ndcg_10: f64,
    strict_all_50: f64,
    missed_any_50: bool,
    missed_all_50: bool,
    latency_ms: u128,
}

impl CaseReceipt {
    fn to_scores(&self) -> CaseScores {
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
struct MetricAccumulator {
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
    fn add(&mut self, scores: CaseScores) {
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

    fn finalize(&self) -> MetricReport {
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
struct MetricReport {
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

#[derive(Debug, Serialize)]
struct BenchSummary {
    benchmark: String,
    evaluation_type: String,
    dataset: String,
    embed_provider: String,
    embed_model: String,
    embed_dims: Option<usize>,
    sleep_enabled: bool,
    top_k: usize,
    total_cases: usize,
    elapsed_secs: f64,
    embed_cache_hits: usize,
    embed_cache_misses: usize,
    all_cases: MetricReport,
    answerable_cases: MetricReport,
    abstention_cases: MetricReport,
    by_question_type: BTreeMap<String, MetricReport>,
}

struct ChunkEmbedTarget {
    event_id: String,
    chunk_index: usize,
    is_user_chunk: bool,
    cache_key: String,
    text: String,
}

struct EmbedCache {
    memory: HashMap<String, Vec<f32>>,
    conn: Option<Connection>,
    hits: usize,
    misses: usize,
}

impl EmbedCache {
    fn open(path: Option<&Path>) -> Result<Self> {
        let conn = match path {
            Some(p) => {
                if let Some(parent) = p.parent() {
                    if !parent.as_os_str().is_empty() {
                        fs::create_dir_all(parent)?;
                    }
                }
                let db = Connection::open(p)?;
                db.execute_batch(
                    "PRAGMA journal_mode = WAL;
                     PRAGMA synchronous = NORMAL;
                     CREATE TABLE IF NOT EXISTS embed_cache (
                         cache_key TEXT PRIMARY KEY,
                         vector BLOB NOT NULL
                     );",
                )?;
                Some(db)
            }
            None => None,
        };
        Ok(Self {
            memory: HashMap::new(),
            conn,
            hits: 0,
            misses: 0,
        })
    }

    fn get(&mut self, key: &str) -> Result<Option<Vec<f32>>> {
        if let Some(vec) = self.memory.get(key) {
            self.hits += 1;
            return Ok(Some(vec.clone()));
        }
        if let Some(ref conn) = self.conn {
            let blob: Option<Vec<u8>> = conn
                .query_row(
                    "SELECT vector FROM embed_cache WHERE cache_key = ?1",
                    params![key],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(bytes) = blob {
                let vec = decode_f32_le(&bytes);
                self.memory.insert(key.to_string(), vec.clone());
                self.hits += 1;
                return Ok(Some(vec));
            }
        }
        self.misses += 1;
        Ok(None)
    }

    fn insert_batch(&mut self, entries: &[(String, Vec<f32>)]) -> Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        for (key, vec) in entries {
            self.memory.insert(key.clone(), vec.clone());
        }
        if let Some(ref conn) = self.conn {
            let tx = conn.unchecked_transaction()?;
            {
                let mut stmt = tx.prepare(
                    "INSERT OR REPLACE INTO embed_cache (cache_key, vector) VALUES (?1, ?2)",
                )?;
                for (key, vec) in entries {
                    let bytes = encode_f32_le(vec);
                    stmt.execute(params![key, bytes])?;
                }
            }
            tx.commit()?;
        }
        Ok(())
    }
}

fn main() {
    if let Err(err) = run() {
        eprintln!("bench_longmemeval error: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args = Args::parse();
    if !args.merge_receipts.is_empty() {
        return run_merge_receipts(&args);
    }

    let dataset_path = args.dataset.as_ref().ok_or_else(|| {
        ElingError::InvalidInput("--dataset is required unless --merge-receipts is set".to_string())
    })?;
    if args.shard_count == 0 || args.shard_index >= args.shard_count {
        return Err(ElingError::InvalidInput(format!(
            "invalid shard configuration: index={} count={}",
            args.shard_index, args.shard_count
        )));
    }

    let started = Instant::now();
    let raw_json = fs::read_to_string(dataset_path)?;
    let mut cases: Vec<LongMemCase> = serde_json::from_str(&raw_json)?;
    if args.offset > 0 {
        cases = cases.into_iter().skip(args.offset).collect();
    }
    if args.limit > 0 && cases.len() > args.limit {
        cases.truncate(args.limit);
    }
    if args.shard_count > 1 {
        cases = cases
            .into_iter()
            .enumerate()
            .filter(|(idx, _)| idx % args.shard_count == args.shard_index)
            .map(|(_, case)| case)
            .collect();
    }

    let embedder = build_embedder(&args)?;
    let use_embeddings = embedder.model_name() != "none";
    let mut cache = EmbedCache::open(args.embed_cache.as_deref())?;

    let mut receipt_writer = match args.receipts_out {
        Some(ref path) => {
            ensure_parent_dir(path)?;
            Some(BufWriter::new(File::create(path)?))
        }
        None => None,
    };

    let mut all_acc = MetricAccumulator::default();
    let mut answerable_acc = MetricAccumulator::default();
    let mut abstention_acc = MetricAccumulator::default();
    let mut by_type_acc: BTreeMap<String, MetricAccumulator> = BTreeMap::new();

    let total = cases.len();
    eprintln!(
        "Starting LongMemEval retrieval benchmark: cases={total}, shard={}/{}, provider={}, model={}, sleep={}",
        args.shard_index,
        args.shard_count,
        args.embed_provider,
        embedder.model_name(),
        args.sleep
    );

    for (idx, case) in cases.iter().enumerate() {
        let (receipt, scores) =
            evaluate_case(case, &args, embedder.as_ref(), use_embeddings, &mut cache)?;

        accumulate_receipt(
            &receipt,
            scores,
            &mut all_acc,
            &mut answerable_acc,
            &mut abstention_acc,
            &mut by_type_acc,
        );

        if let Some(ref mut writer) = receipt_writer {
            writeln!(writer, "{}", serde_json::to_string(&receipt)?)?;
        }

        let done = idx + 1;
        if args.progress_every > 0 && (done % args.progress_every == 0 || done == total) {
            let interim = all_acc.finalize();
            eprintln!(
                "[shard {}/{} {done}/{total}] cov@5={:.1}% any@5={:.1}% strict@5={:.1}% cov@10={:.1}% ndcg@5={:.3} cache_hit={}/{} elapsed={:.1}s",
                args.shard_index,
                args.shard_count,
                interim.coverage_5 * 100.0,
                interim.recall_any_5 * 100.0,
                interim.strict_all_5 * 100.0,
                interim.coverage_10 * 100.0,
                interim.ndcg_5,
                cache.hits,
                cache.hits + cache.misses,
                started.elapsed().as_secs_f64()
            );
        }
    }

    if let Some(ref mut writer) = receipt_writer {
        writer.flush()?;
    }

    let summary = BenchSummary {
        benchmark: "LongMemEval".to_string(),
        evaluation_type: "retrieval_only".to_string(),
        dataset: dataset_path.display().to_string(),
        embed_provider: args.embed_provider.clone(),
        embed_model: embedder.model_name().to_string(),
        embed_dims: args.embed_dims,
        sleep_enabled: args.sleep,
        top_k: args.top_k,
        total_cases: total,
        elapsed_secs: started.elapsed().as_secs_f64(),
        embed_cache_hits: cache.hits,
        embed_cache_misses: cache.misses,
        all_cases: all_acc.finalize(),
        answerable_cases: answerable_acc.finalize(),
        abstention_cases: abstention_acc.finalize(),
        by_question_type: finalize_by_type(by_type_acc),
    };

    write_summary_outputs(&args, &summary)
}

fn run_merge_receipts(args: &Args) -> Result<()> {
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

    let summary = BenchSummary {
        benchmark: "LongMemEval".to_string(),
        evaluation_type: "retrieval_only".to_string(),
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
        all_cases: all_acc.finalize(),
        answerable_cases: answerable_acc.finalize(),
        abstention_cases: abstention_acc.finalize(),
        by_question_type: finalize_by_type(by_type_acc),
    };

    write_summary_outputs(args, &summary)
}

fn accumulate_receipt(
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

fn finalize_by_type(acc: BTreeMap<String, MetricAccumulator>) -> BTreeMap<String, MetricReport> {
    acc.into_iter().map(|(k, v)| (k, v.finalize())).collect()
}

fn write_summary_outputs(args: &Args, summary: &BenchSummary) -> Result<()> {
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

fn evaluate_case(
    case: &LongMemCase,
    args: &Args,
    embedder: &dyn Embedder,
    use_embeddings: bool,
    cache: &mut EmbedCache,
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
    };
    Ok((receipt, scores))
}

fn populate_chunk_embeddings(
    store: &MemoryStore,
    scope: &ScopeUri,
    embedder: &dyn Embedder,
    cache: &mut EmbedCache,
    targets: &[ChunkEmbedTarget],
    args: &Args,
) -> Result<()> {
    let mut resolved: HashMap<String, Vec<f32>> = HashMap::new();
    let mut missing: Vec<(String, String)> = Vec::new();
    let mut queued_keys: HashSet<String> = HashSet::new();

    for target in targets {
        if resolved.contains_key(&target.cache_key) {
            continue;
        }
        if let Some(vec) = cache.get(&target.cache_key)? {
            resolved.insert(target.cache_key.clone(), vec);
        } else if queued_keys.insert(target.cache_key.clone()) {
            missing.push((target.cache_key.clone(), target.text.clone()));
        }
    }

    missing.sort_by_key(|(_, text)| text.len());

    let mut new_entries: Vec<(String, Vec<f32>)> = Vec::new();
    let effective_batch = args.embed_batch_size.max(1);
    let char_budget = args.embed_batch_chars.max(2_000);
    let mut cursor = 0;

    while cursor < missing.len() {
        let mut batch_keys = Vec::new();
        let mut batch_texts = Vec::new();
        let mut batch_chars = 0usize;

        while cursor < missing.len() && batch_texts.len() < effective_batch {
            let next_len = missing[cursor].1.len();
            if !batch_texts.is_empty() && batch_chars + next_len > char_budget {
                break;
            }
            batch_chars += next_len;
            batch_keys.push(missing[cursor].0.clone());
            batch_texts.push(missing[cursor].1.clone());
            cursor += 1;
        }

        let vectors = embed_texts_resilient(embedder, &batch_texts)?;
        for (key, maybe_vec) in batch_keys.into_iter().zip(vectors) {
            if let Some(vec) = maybe_vec {
                resolved.insert(key.clone(), vec.clone());
                new_entries.push((key, vec));
            }
        }
    }

    cache.insert_batch(&new_entries)?;

    let model_name = embedder.model_name();
    let mut batch_entries: Vec<ChunkVectorEntry<'_>> = Vec::with_capacity(targets.len());
    for target in targets {
        if let Some(vec) = resolved.get(&target.cache_key) {
            batch_entries.push(ChunkVectorEntry {
                record_id: &target.event_id,
                chunk_index: target.chunk_index,
                record_kind: CandidateKind::RawEvent,
                scope_uri: scope,
                model_name,
                vector: vec.as_slice(),
                is_user_chunk: target.is_user_chunk,
            });
        }
    }
    store.upsert_chunk_vectors_batch(&batch_entries)?;
    Ok(())
}

fn embed_texts_resilient(
    embedder: &dyn Embedder,
    texts: &[String],
) -> Result<Vec<Option<Vec<f32>>>> {
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    match embedder.embed_documents(texts) {
        Ok(vecs) => Ok(vecs),
        Err(first_err) => {
            if texts.len() == 1 {
                let single = &texts[0];
                let fallback_chars = (single.chars().count() / 2).max(800);
                let shorter = truncate_utf8(single, fallback_chars).to_string();
                if shorter.len() < single.len() {
                    return embedder.embed_documents(&[shorter]);
                }
                return Err(first_err);
            }
            let mut out = Vec::with_capacity(texts.len());
            for text in texts {
                let mut single_res = embed_texts_resilient(embedder, std::slice::from_ref(text))?;
                out.push(single_res.pop().flatten());
            }
            Ok(out)
        }
    }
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

fn score_retrieval(ranked_sessions: &[String], gold: &HashSet<&str>) -> CaseScores {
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

fn format_session_content(date_iso: Option<&str>, turns: &[LongMemTurn]) -> String {
    let mut out = String::new();
    if let Some(ts) = date_iso {
        let _ = writeln!(&mut out, "[{ts}]");
    }
    for turn in turns {
        let text = turn.content.trim();
        if text.is_empty() {
            continue;
        }
        let role_lower = turn.role.to_lowercase();
        let role = match role_lower.as_str() {
            "user" => "User",
            "assistant" => "Assistant",
            other => other,
        };
        let _ = writeln!(&mut out, "{role}: {text}");
    }
    out.trim().to_string()
}

fn parse_longmem_date(raw: &str, default_secs: &str) -> Option<String> {
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    let date_tok = tokens.first()?;
    let date_parts: Vec<&str> = date_tok.split('/').collect();
    if date_parts.len() != 3 {
        return None;
    }
    let (y, m, d) = (date_parts[0], date_parts[1], date_parts[2]);
    if y.len() != 4
        || m.len() != 2
        || d.len() != 2
        || !y.bytes().all(|b| b.is_ascii_digit())
        || !m.bytes().all(|b| b.is_ascii_digit())
        || !d.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let time_tok = tokens.iter().rev().find(|t| t.contains(':'));
    let (hh, mm, ss) = match time_tok {
        Some(t) => {
            let parts: Vec<&str> = t.split(':').collect();
            if parts.len() >= 2
                && parts[0].len() == 2
                && parts[1].len() == 2
                && parts[0].bytes().all(|b| b.is_ascii_digit())
                && parts[1].bytes().all(|b| b.is_ascii_digit())
            {
                let sec = parts
                    .get(2)
                    .filter(|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit()))
                    .copied()
                    .unwrap_or(default_secs);
                (parts[0], parts[1], sec)
            } else {
                ("00", "00", default_secs)
            }
        }
        None => ("00", "00", default_secs),
    };
    Some(format!("{y}-{m}-{d}T{hh}:{mm}:{ss}Z"))
}

fn truncate_utf8(text: &str, max_chars: usize) -> &str {
    if max_chars == 0 {
        return "";
    }
    match text.char_indices().nth(max_chars) {
        Some((byte_idx, _)) => &text[..byte_idx],
        None => text,
    }
}

fn encode_f32_le(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 4);
    for &v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn decode_f32_le(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

fn ensure_parent_dir(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    Ok(())
}

fn format_dims_tag(dims: Option<usize>) -> String {
    match dims {
        Some(d) => d.to_string(),
        None => "full".to_string(),
    }
}

fn render_markdown_summary(summary: &BenchSummary) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
