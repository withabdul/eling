use std::collections::{HashMap, HashSet};

use crate::core::domain::CandidateKind;

use super::gather::CandidateSignals;

const RANK_K: f64 = 20.0;

pub(super) type ScoreMap = HashMap<(String, CandidateKind), f64>;

pub(super) fn rank_decay(rank: usize) -> f64 {
    (RANK_K + 1.0) / (RANK_K + (rank as f64) + 1.0)
}

pub(super) fn compute_dense_channel(
    signals: &HashMap<(String, CandidateKind), CandidateSignals>,
) -> ScoreMap {
    let mut raw: Vec<((String, CandidateKind), f64)> = Vec::new();
    for (key, s) in signals {
        let has_chunk = s.dense_chunk_max > 0.0;
        let has_doc = s.dense_doc > 0.0;
        let val = match (has_chunk, has_doc) {
            (true, true) => {
                0.72 * s.dense_chunk_max + 0.18 * s.dense_chunk_top2 + 0.10 * s.dense_doc
            }
            (true, false) => 0.80 * s.dense_chunk_max + 0.20 * s.dense_chunk_top2,
            (false, true) => s.dense_doc,
            (false, false) => 0.0,
        };
        if val > 0.0 {
            raw.push((key.clone(), val));
        }
    }
    if raw.is_empty() {
        return HashMap::new();
    }
    raw.sort_by(|a, b| b.1.total_cmp(&a.1));
    let max_val = raw[0].1;
    let floor = (max_val - 0.30).max(0.0);
    let span = (max_val - floor).max(1e-6);

    let mut out = HashMap::with_capacity(raw.len());
    for (rank, (key, val)) in raw.into_iter().enumerate() {
        let mag = ((val - floor) / span).clamp(0.0, 1.0);
        let rrf = rank_decay(rank);
        out.insert(key, 0.72 * mag + 0.28 * rrf);
    }
    out
}

pub(super) fn compute_lexical_channel(
    signals: &HashMap<(String, CandidateKind), CandidateSignals>,
) -> ScoreMap {
    let doc_norm = normalize_scored_channel(signals, |s| s.fts_doc);
    let chunk_norm = normalize_scored_channel(signals, |s| {
        if s.fts_chunk_max > 0.0 {
            0.78 * s.fts_chunk_max + 0.22 * s.fts_chunk_top2
        } else {
            0.0
        }
    });
    let phrase_norm = normalize_scored_channel(signals, |s| s.fts_phrase);
    let sqe_norm = normalize_scored_channel(signals, |s| s.sqe);

    let mut out = HashMap::new();
    for (key, s) in signals {
        let d = doc_norm.get(key).copied().unwrap_or(0.0);
        let c = chunk_norm.get(key).copied().unwrap_or(0.0);
        let p = phrase_norm.get(key).copied().unwrap_or(0.0);
        let q = sqe_norm.get(key).copied().unwrap_or(0.0);

        let primary = if key.1 == CandidateKind::RawEvent && !chunk_norm.is_empty() {
            if !phrase_norm.is_empty() {
                0.55 * c + 0.33 * d + 0.12 * p
            } else {
                0.62 * c + 0.38 * d
            }
        } else if !phrase_norm.is_empty() {
            0.85 * d + 0.15 * p
        } else {
            d
        };

        let mut combined = primary;
        if q > 0.0 {
            combined = combined.max(0.65 * q);
        }
        if s.literal > 0.0 {
            combined = combined.max(0.75 * s.literal);
        }
        if combined > 0.0 {
            out.insert(key.clone(), combined.clamp(0.0, 1.0));
        }
    }
    out
}

fn normalize_scored_channel<F>(
    signals: &HashMap<(String, CandidateKind), CandidateSignals>,
    extractor: F,
) -> ScoreMap
where
    F: Fn(&CandidateSignals) -> f64,
{
    let mut items: Vec<((String, CandidateKind), f64)> = signals
        .iter()
        .filter_map(|(k, s)| {
            let v = extractor(s);
            if v > 0.0 {
                Some((k.clone(), v))
            } else {
                None
            }
        })
        .collect();
    if items.is_empty() {
        return HashMap::new();
    }
    items.sort_by(|a, b| b.1.total_cmp(&a.1));
    let max_val = items[0].1.max(1e-6);

    let mut out = HashMap::with_capacity(items.len());
    for (rank, (key, val)) in items.into_iter().enumerate() {
        let mag = (val / max_val).clamp(0.0, 1.0);
        let rrf = rank_decay(rank);
        out.insert(key, 0.75 * mag + 0.25 * rrf);
    }
    out
}

pub(super) fn compute_simple_channel<F>(
    signals: &HashMap<(String, CandidateKind), CandidateSignals>,
    extractor: F,
) -> ScoreMap
where
    F: Fn(&CandidateSignals) -> f64,
{
    let mut max_val = 0.0_f64;
    for s in signals.values() {
        let v = extractor(s);
        if v > max_val {
            max_val = v;
        }
    }
    if max_val <= 0.0 {
        return HashMap::new();
    }
    let mut out = HashMap::new();
    for (k, s) in signals {
        let v = extractor(s);
        if v > 0.0 {
            out.insert(k.clone(), (v / max_val).clamp(0.0, 1.0));
        }
    }
    out
}

pub(super) fn compute_pool_idf(
    query_tokens: &[String],
    doc_token_sets: &[HashSet<String>],
) -> HashMap<String, f64> {
    let mut idf = HashMap::new();
    if query_tokens.is_empty() || doc_token_sets.is_empty() {
        return idf;
    }
    let n = doc_token_sets.len() as f64;
    for tok in query_tokens {
        let df = doc_token_sets
            .iter()
            .filter(|set| set.contains(tok))
            .count() as f64;
        let weight = ((n + 1.0) / (df + 1.0)).ln() + 1.0;
        idf.insert(tok.clone(), weight);
    }
    idf
}
