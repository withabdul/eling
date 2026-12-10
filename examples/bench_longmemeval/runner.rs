use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;
use std::time::Instant;

use eling::core::error::{ElingError, Result};

use crate::cli::{build_embedder, build_qa_clients, ensure_parent_dir, Args};
use crate::dataset::LongMemCase;
use crate::embed_cache::EmbedCache;
use crate::evaluate::{evaluate_case, evaluate_replay_case, QaRunner};
use crate::metrics::{
    accumulate_receipt, finalize_by_type, BenchSummary, CaseReceipt, MetricAccumulator,
};
use crate::qa::QaFocusMode;
use crate::report::write_summary_outputs;

struct AccState {
    all: MetricAccumulator,
    answerable: MetricAccumulator,
    abstention: MetricAccumulator,
    by_type: BTreeMap<String, MetricAccumulator>,
    completed_ids: HashSet<String>,
}

impl AccState {
    fn new() -> Self {
        Self {
            all: MetricAccumulator::default(),
            answerable: MetricAccumulator::default(),
            abstention: MetricAccumulator::default(),
            by_type: BTreeMap::new(),
            completed_ids: HashSet::new(),
        }
    }

    fn record(&mut self, receipt: &CaseReceipt) {
        accumulate_receipt(
            receipt,
            receipt.to_scores(),
            &mut self.all,
            &mut self.answerable,
            &mut self.abstention,
            &mut self.by_type,
        );
    }
}

pub(crate) fn load_and_slice_cases(dataset_path: &Path, args: &Args) -> Result<Vec<LongMemCase>> {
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
    Ok(cases)
}

fn open_receipt_writer_and_resume(
    args: &Args,
    acc: &mut AccState,
) -> Result<Option<BufWriter<File>>> {
    let Some(ref path) = args.receipts_out else {
        return Ok(None);
    };
    if args.resume && path.exists() {
        let file = File::open(path)?;
        let reader = BufReader::new(file);
        for line in reader.lines() {
            let trimmed = line?;
            if trimmed.trim().is_empty() {
                continue;
            }
            let receipt: CaseReceipt = serde_json::from_str(&trimmed)?;
            if acc.completed_ids.insert(receipt.question_id.clone()) {
                acc.record(&receipt);
            }
        }
        let append_file = OpenOptions::new().create(true).append(true).open(path)?;
        return Ok(Some(BufWriter::new(append_file)));
    }
    ensure_parent_dir(path)?;
    Ok(Some(BufWriter::new(File::create(path)?)))
}

pub(crate) fn run_replay_mode(
    args: &Args,
    dataset_path: &Path,
    receipts_path: &Path,
    cases: &[LongMemCase],
) -> Result<()> {
    if args.qa_top_k > 10 {
        return Err(ElingError::InvalidInput(
            "replay mode supports --qa-top-k <= 10 because retrieval receipts store top10_session_ids; use --e2e inline mode for larger qa_top_k".to_string(),
        ));
    }

    let started = Instant::now();
    let prior_map = load_prior_receipts(receipts_path)?;
    let focus_mode = QaFocusMode::parse(&args.qa_focus_mode)?;
    let (answerer, judge, qa_summary_cfg) = build_qa_clients(args)?;
    let runner = QaRunner {
        answerer: &answerer,
        judge: &judge,
        qa_top_k: args.qa_top_k,
        qa_max_context_chars: args.qa_max_context_chars,
        qa_focus_mode: focus_mode,
        qa_max_assistant_turns: args.qa_max_assistant_turns,
        delay_ms: args.llm_delay_ms,
    };

    let mut acc = AccState::new();
    let mut writer = open_receipt_writer_and_resume(args, &mut acc)?;
    let total = cases.len();
    eprintln!(
        "Starting LongMemEval E2E QA replay: cases={total}, resumed={}, shard={}/{}, qa_top_k={}, focus={}, max_asst={}, answer={}/{}, judge={}/{}",
        acc.completed_ids.len(),
        args.shard_index,
        args.shard_count,
        args.qa_top_k,
        focus_mode.as_str(),
        args.qa_max_assistant_turns,
        qa_summary_cfg.answer_provider,
        qa_summary_cfg.answer_model,
        qa_summary_cfg.judge_provider,
        qa_summary_cfg.judge_model
    );

    for (idx, case) in cases.iter().enumerate() {
        if acc.completed_ids.contains(&case.question_id) {
            continue;
        }
        let prior = prior_map.get(&case.question_id).ok_or_else(|| {
            ElingError::InvalidInput(format!(
                "missing prior receipt for question_id={}",
                case.question_id
            ))
        })?;
        let receipt = evaluate_replay_case(case, prior, &runner)?;
        acc.record(&receipt);

        if let Some(ref mut w) = writer {
            writeln!(w, "{}", serde_json::to_string(&receipt)?)?;
            w.flush()?;
        }
        log_progress(args, &acc, idx + 1, total, None, &started, true);
    }

    let summary = BenchSummary {
        benchmark: "LongMemEval".to_string(),
        evaluation_type: "e2e_qa".to_string(),
        dataset: dataset_path.display().to_string(),
        embed_provider: args.embed_provider.clone(),
        embed_model: if args.embed_provider == "none" {
            "none".to_string()
        } else {
            args.embed_model.clone()
        },
        embed_dims: args.embed_dims,
        sleep_enabled: args.sleep,
        top_k: args.top_k,
        total_cases: total,
        elapsed_secs: started.elapsed().as_secs_f64(),
        embed_cache_hits: 0,
        embed_cache_misses: 0,
        qa_config: Some(qa_summary_cfg),
        all_cases: acc.all.finalize(),
        answerable_cases: acc.answerable.finalize(),
        abstention_cases: acc.abstention.finalize(),
        by_question_type: finalize_by_type(acc.by_type),
    };
    write_summary_outputs(args, &summary)
}

fn load_prior_receipts(path: &Path) -> Result<HashMap<String, CaseReceipt>> {
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    let mut map = HashMap::new();
    for line in reader.lines() {
        let trimmed = line?;
        if trimmed.trim().is_empty() {
            continue;
        }
        let receipt: CaseReceipt = serde_json::from_str(&trimmed)?;
        map.insert(receipt.question_id.clone(), receipt);
    }
    Ok(map)
}

pub(crate) fn run_inline_mode(
    args: &Args,
    dataset_path: &Path,
    cases: &[LongMemCase],
) -> Result<()> {
    let started = Instant::now();
    let embedder = build_embedder(args)?;
    let use_embeddings = embedder.model_name() != "none";
    let mut cache = EmbedCache::open(args.embed_cache.as_deref())?;

    let focus_mode = QaFocusMode::parse(&args.qa_focus_mode)?;
    let qa_clients = if args.e2e {
        Some(build_qa_clients(args)?)
    } else {
        None
    };

    let mut acc = AccState::new();
    let mut writer = open_receipt_writer_and_resume(args, &mut acc)?;
    let total = cases.len();
    eprintln!(
        "Starting LongMemEval {} benchmark: cases={total}, resumed={}, shard={}/{}, provider={}, model={}, sleep={}",
        if args.e2e { "E2E QA" } else { "retrieval" },
        acc.completed_ids.len(),
        args.shard_index,
        args.shard_count,
        args.embed_provider,
        embedder.model_name(),
        args.sleep
    );

    let qa_runner = qa_clients.as_ref().map(|(ans, jdg, _)| QaRunner {
        answerer: ans,
        judge: jdg,
        qa_top_k: args.qa_top_k,
        qa_max_context_chars: args.qa_max_context_chars,
        qa_focus_mode: focus_mode,
        qa_max_assistant_turns: args.qa_max_assistant_turns,
        delay_ms: args.llm_delay_ms,
    });

    for (idx, case) in cases.iter().enumerate() {
        if acc.completed_ids.contains(&case.question_id) {
            continue;
        }
        let (receipt, _) = evaluate_case(
            case,
            args,
            embedder.as_ref(),
            use_embeddings,
            &mut cache,
            qa_runner.as_ref(),
        )?;
        acc.record(&receipt);

        if let Some(ref mut w) = writer {
            writeln!(w, "{}", serde_json::to_string(&receipt)?)?;
            if args.e2e {
                w.flush()?;
            }
        }
        log_progress(args, &acc, idx + 1, total, Some(&cache), &started, args.e2e);
    }

    if let Some(ref mut w) = writer {
        w.flush()?;
    }

    let qa_config = qa_clients.map(|(_, _, cfg)| cfg);
    let summary = BenchSummary {
        benchmark: "LongMemEval".to_string(),
        evaluation_type: if args.e2e {
            "e2e_qa".to_string()
        } else {
            "retrieval_only".to_string()
        },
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
        qa_config,
        all_cases: acc.all.finalize(),
        answerable_cases: acc.answerable.finalize(),
        abstention_cases: acc.abstention.finalize(),
        by_question_type: finalize_by_type(acc.by_type),
    };

    write_summary_outputs(args, &summary)
}

fn log_progress(
    args: &Args,
    acc: &AccState,
    done: usize,
    total: usize,
    cache: Option<&EmbedCache>,
    started: &Instant,
    e2e: bool,
) {
    if args.progress_every == 0 || (done % args.progress_every != 0 && done != total) {
        return;
    }
    let interim = acc.all.finalize();
    let (hits, misses) = cache.map(|c| (c.hits, c.misses)).unwrap_or((0, 0));
    if e2e {
        let qa_acc = interim.qa_accuracy.unwrap_or(0.0) * 100.0;
        eprintln!(
            "[shard {}/{} {done}/{total}] qa_acc={qa_acc:.1}% ({}/{}) cov@5={:.1}% cov@10={:.1}% all@5={:.1}% tokens={} elapsed={:.1}s",
            args.shard_index,
            args.shard_count,
            interim.qa_correct,
            interim.qa_evaluated,
            interim.coverage_5 * 100.0,
            interim.coverage_10 * 100.0,
            interim.strict_all_5 * 100.0,
            interim.total_prompt_tokens + interim.total_completion_tokens,
            started.elapsed().as_secs_f64()
        );
    } else {
        eprintln!(
            "[shard {}/{} {done}/{total}] cov@5={:.1}% any@5={:.1}% strict@5={:.1}% cov@10={:.1}% ndcg@5={:.3} cache_hit={}/{} elapsed={:.1}s",
            args.shard_index,
            args.shard_count,
            interim.coverage_5 * 100.0,
            interim.recall_any_5 * 100.0,
            interim.strict_all_5 * 100.0,
            interim.coverage_10 * 100.0,
            interim.ndcg_5,
            hits,
            hits + misses,
            started.elapsed().as_secs_f64()
        );
    }
}
