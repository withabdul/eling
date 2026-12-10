use crate::core::domain::ScoredCandidate;

use super::super::{DecisionClient, DecisionRequest};

const RECALL_FILTER_DROP_PROB: f64 = 0.35;
const RECALL_FILTER_MIN_CONF: f64 = 0.65;
const RECALL_FILTER_MAX_CANDIDATES: usize = 12;

pub fn filter_and_rerank_candidates(
    client: &dyn DecisionClient,
    query: &str,
    candidates: &mut Vec<ScoredCandidate>,
) -> bool {
    if client.is_heuristic() || candidates.is_empty() || query.trim().is_empty() {
        return false;
    }

    let eval_count = candidates.len().min(RECALL_FILTER_MAX_CANDIDATES);
    let mut context = format!("USER QUERY:\n{}\n\nCANDIDATES:\n", query.trim());
    let mut request = DecisionRequest::new("");
    for (idx, cand) in candidates.iter().take(eval_count).enumerate() {
        let snippet: String = cand
            .content
            .replace(['\r', '\n'], " ")
            .chars()
            .take(280)
            .collect();
        context.push_str(&format!("[c{idx}] ({}) {}\n", cand.occurred_at, snippet));
        request = request.with_noul(
            format!("rel_{idx}"),
            format!(
                "Is candidate [c{idx}] directly relevant or useful for answering the user query?"
            ),
        );
    }
    request.context = context;

    let Ok(resp) = client.evaluate(&request) else {
        return false;
    };
    if resp.fallback_used {
        return false;
    }

    let mut kept = Vec::with_capacity(candidates.len());
    for (idx, mut cand) in candidates.drain(..).enumerate() {
        if idx < eval_count {
            if let Some((prob, conf)) = resp.get(&format!("rel_{idx}")).and_then(|a| a.as_noul()) {
                if prob < RECALL_FILTER_DROP_PROB && conf >= RECALL_FILTER_MIN_CONF {
                    continue;
                }
                cand.score = 0.65 * cand.score + 0.35 * prob;
            }
        }
        kept.push(cand);
    }
    kept.sort_by(|a, b| b.score.total_cmp(&a.score));
    *candidates = kept;
    true
}
