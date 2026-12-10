use std::collections::{HashMap, HashSet};

use crate::core::chunking::{
    format_turn, parse_dialogue_turns, split_leading_iso_header, ParsedTurn, TurnRole,
};
use crate::core::domain::RecallResult;
use crate::retrieval::channels::compute_pool_idf;
use crate::retrieval::expand::{
    content_tokens, document_token_set, idf_weighted_coverage, proper_noun_tokens,
};
use crate::retrieval::render::render_context_blocks;

pub const DEFAULT_MAX_ASSISTANT_TURNS: usize = 8;
pub const DEFAULT_MIN_DIALOGUE_CHARS: usize = 1_200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextFocusConfig {
    pub enabled: bool,
    pub max_assistant_turns: usize,
    pub max_context_chars: usize,
    pub min_dialogue_chars: usize,
}

impl Default for ContextFocusConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_assistant_turns: DEFAULT_MAX_ASSISTANT_TURNS,
            max_context_chars: 0,
            min_dialogue_chars: DEFAULT_MIN_DIALOGUE_CHARS,
        }
    }
}

impl ContextFocusConfig {
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            ..Self::default()
        }
    }

    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Ok(raw) = std::env::var("ELING_CONTEXT_FOCUS") {
            let lower = raw.trim().to_ascii_lowercase();
            match lower.as_str() {
                "0" | "false" | "off" | "no" | "full" => cfg.enabled = false,
                "1" | "true" | "on" | "yes" | "focused" => cfg.enabled = true,
                _ => {}
            }
        }
        if let Some(n) = parse_env_usize("ELING_CONTEXT_MAX_ASSISTANT_TURNS") {
            cfg.max_assistant_turns = n;
        }
        if let Some(n) = parse_env_usize("ELING_CONTEXT_MAX_CHARS") {
            cfg.max_context_chars = n;
        }
        if let Some(n) = parse_env_usize("ELING_CONTEXT_MIN_DIALOGUE_CHARS") {
            cfg.min_dialogue_chars = n;
        }
        cfg
    }
}

enum ParsedRecord {
    Verbatim,
    Dialogue {
        header: Option<String>,
        turns: Vec<ParsedTurn>,
    },
}

struct AssistantTurnCandidate {
    record_idx: usize,
    turn_idx: usize,
    session_rank: usize,
    prev_user_turn_idx: Option<usize>,
    turn_tokens: HashSet<String>,
    rendered_chars: usize,
    score: f64,
}

pub fn focus_recall_result(
    query_text: &str,
    result: &RecallResult,
    config: ContextFocusConfig,
) -> RecallResult {
    focus_recall_result_for_render(query_text, result, true, config)
}

pub(crate) fn focus_recall_result_for_render(
    query_text: &str,
    result: &RecallResult,
    include_standing_rules: bool,
    config: ContextFocusConfig,
) -> RecallResult {
    if !config.enabled || result.raw_evidence.is_empty() {
        return result.clone();
    }

    let parsed_records = parse_records(result, config.min_dialogue_chars);
    if !parsed_records
        .iter()
        .any(|record| matches!(record, ParsedRecord::Dialogue { .. }))
    {
        return result.clone();
    }

    let session_ranks = compute_session_ranks(result);
    let mut candidates = collect_assistant_candidates(&parsed_records, &session_ranks);
    if candidates.is_empty() {
        return result.clone();
    }

    score_assistant_candidates(query_text, &parsed_records, &mut candidates);
    sort_candidates_deterministic(&mut candidates);

    let best_per_record = best_turn_index_per_record(&candidates);
    let base_chars = if config.max_context_chars > 0 {
        let base_result =
            rebuild_result(result, &parsed_records, &HashSet::new(), &best_per_record);
        render_context_blocks(&base_result, include_standing_rules)
            .chars()
            .count()
    } else {
        0
    };

    let selected = select_assistant_turns(&candidates, config, base_chars);
    rebuild_result(result, &parsed_records, &selected, &best_per_record)
}

fn parse_env_usize(key: &str) -> Option<usize> {
    std::env::var(key)
        .ok()
        .and_then(|raw| raw.trim().parse::<usize>().ok())
}

fn parse_records(result: &RecallResult, min_dialogue_chars: usize) -> Vec<ParsedRecord> {
    result
        .raw_evidence
        .iter()
        .map(|cand| {
            let trimmed = cand.content.trim();
            let (header, body) = split_leading_iso_header(trimmed);
            let turns = parse_dialogue_turns(body);
            let has_assistant = turns.iter().any(|t| t.role == TurnRole::Assistant);
            if turns.is_empty() || !has_assistant || body.chars().count() < min_dialogue_chars {
                ParsedRecord::Verbatim
            } else {
                ParsedRecord::Dialogue {
                    header: header.map(str::to_string),
                    turns,
                }
            }
        })
        .collect()
}

fn compute_session_ranks(result: &RecallResult) -> Vec<usize> {
    let mut order: Vec<usize> = (0..result.raw_evidence.len()).collect();
    order.sort_by(|&a, &b| {
        result.raw_evidence[b]
            .score
            .total_cmp(&result.raw_evidence[a].score)
            .then_with(|| a.cmp(&b))
    });
    let mut ranks = vec![0usize; result.raw_evidence.len()];
    for (rank, idx) in order.into_iter().enumerate() {
        ranks[idx] = rank;
    }
    ranks
}

fn collect_assistant_candidates(
    parsed_records: &[ParsedRecord],
    session_ranks: &[usize],
) -> Vec<AssistantTurnCandidate> {
    let mut candidates = Vec::new();
    for (record_idx, record) in parsed_records.iter().enumerate() {
        let ParsedRecord::Dialogue { turns, .. } = record else {
            continue;
        };
        let session_rank = session_ranks[record_idx];
        let mut last_user_idx: Option<usize> = None;
        for (turn_idx, turn) in turns.iter().enumerate() {
            match turn.role {
                TurnRole::User => last_user_idx = Some(turn_idx),
                TurnRole::Other => last_user_idx = None,
                TurnRole::Assistant => {
                    let rendered_chars = format_turn(turn).chars().count() + 1;
                    candidates.push(AssistantTurnCandidate {
                        record_idx,
                        turn_idx,
                        session_rank,
                        prev_user_turn_idx: last_user_idx,
                        turn_tokens: document_token_set(&turn.body),
                        rendered_chars,
                        score: 0.0,
                    });
                }
            }
        }
    }
    candidates
}

fn score_assistant_candidates(
    query_text: &str,
    parsed_records: &[ParsedRecord],
    candidates: &mut [AssistantTurnCandidate],
) {
    let q_tokens = content_tokens(query_text);
    let proper_nouns = proper_noun_tokens(query_text);
    let pool_sets: Vec<HashSet<String>> =
        candidates.iter().map(|c| c.turn_tokens.clone()).collect();
    let idf_map = compute_pool_idf(&q_tokens, &pool_sets);
    let mut user_token_cache: HashMap<(usize, usize), HashSet<String>> = HashMap::new();

    for cand in candidates.iter_mut() {
        let direct_cov =
            idf_weighted_coverage(&q_tokens, &cand.turn_tokens, &idf_map, &proper_nouns);
        let prev_user_cov = cand
            .prev_user_turn_idx
            .map(|user_idx| {
                let key = (cand.record_idx, user_idx);
                let tokens = user_token_cache.entry(key).or_insert_with(|| {
                    match &parsed_records[cand.record_idx] {
                        ParsedRecord::Dialogue { turns, .. } => {
                            document_token_set(&turns[user_idx].body)
                        }
                        ParsedRecord::Verbatim => HashSet::new(),
                    }
                });
                idf_weighted_coverage(&q_tokens, tokens, &idf_map, &proper_nouns)
            })
            .unwrap_or(0.0);
        let proper_noun_cov = if proper_nouns.is_empty() {
            0.0
        } else {
            let hits = proper_nouns
                .iter()
                .filter(|pn| cand.turn_tokens.contains(pn.as_str()))
                .count();
            (hits as f64) / (proper_nouns.len() as f64)
        };
        let rank_prior = 1.0 / (cand.session_rank as f64 + 1.0);
        cand.score =
            0.65 * direct_cov + 0.20 * prev_user_cov + 0.10 * proper_noun_cov + 0.15 * rank_prior;
    }
}

fn sort_candidates_deterministic(candidates: &mut [AssistantTurnCandidate]) {
    candidates.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.session_rank.cmp(&b.session_rank))
            .then_with(|| a.record_idx.cmp(&b.record_idx))
            .then_with(|| a.turn_idx.cmp(&b.turn_idx))
    });
}

fn best_turn_index_per_record(candidates: &[AssistantTurnCandidate]) -> HashMap<usize, usize> {
    let mut best = HashMap::new();
    for cand in candidates {
        best.entry(cand.record_idx).or_insert(cand.turn_idx);
    }
    best
}

fn select_assistant_turns(
    sorted_candidates: &[AssistantTurnCandidate],
    config: ContextFocusConfig,
    base_chars: usize,
) -> HashSet<(usize, usize)> {
    let mut selected = HashSet::new();
    let max_turns = if config.max_assistant_turns == 0 && config.max_context_chars > 0 {
        usize::MAX
    } else {
        config.max_assistant_turns
    };
    let mut used_chars = base_chars;

    for cand in sorted_candidates {
        if selected.len() >= max_turns {
            break;
        }
        if config.max_context_chars > 0
            && used_chars.saturating_add(cand.rendered_chars) > config.max_context_chars
        {
            continue;
        }
        selected.insert((cand.record_idx, cand.turn_idx));
        used_chars = used_chars.saturating_add(cand.rendered_chars);
    }

    selected
}

fn rebuild_result(
    result: &RecallResult,
    parsed_records: &[ParsedRecord],
    selected: &HashSet<(usize, usize)>,
    best_per_record: &HashMap<usize, usize>,
) -> RecallResult {
    let raw_evidence = result
        .raw_evidence
        .iter()
        .enumerate()
        .map(|(record_idx, cand)| match &parsed_records[record_idx] {
            ParsedRecord::Verbatim => cand.clone(),
            ParsedRecord::Dialogue { header, turns } => {
                let mut lines = Vec::new();
                if let Some(ref hdr) = header {
                    lines.push(hdr.clone());
                }
                let mut kept_turns = 0usize;
                for (turn_idx, turn) in turns.iter().enumerate() {
                    if turn.role != TurnRole::Assistant
                        || selected.contains(&(record_idx, turn_idx))
                    {
                        lines.push(format_turn(turn));
                        kept_turns += 1;
                    }
                }
                if kept_turns == 0 {
                    let fallback_idx = best_per_record.get(&record_idx).copied().unwrap_or(0);
                    if let Some(turn) = turns.get(fallback_idx) {
                        lines.push(format_turn(turn));
                    }
                }
                let mut updated = cand.clone();
                updated.content = lines.join("\n");
                updated
            }
        })
        .collect();

    RecallResult {
        standing_rules: result.standing_rules.clone(),
        raw_evidence,
        distilled_notes: result.distilled_notes.clone(),
        contested_items: result.contested_items.clone(),
        recent_turns: result.recent_turns.clone(),
        new_injected_ids: result.new_injected_ids.clone(),
    }
}
