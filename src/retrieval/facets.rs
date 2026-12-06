use std::collections::HashSet;

use crate::store::is_retrieval_stopword;

const MAX_FACETS: usize = 3;

const CLAUSE_SEPARATORS: &[&str] = &[
    " before or after ",
    " versus ",
    " vs. ",
    " vs ",
    " compared to ",
    " compared with ",
    " as well as ",
    " or ",
    " before ",
    " after ",
    " and ",
];

const BOILERPLATE_PREFIXES: &[&str] = &[
    "which happened first",
    "which came first",
    "what happened first",
    "how many days passed between",
    "how many days elapsed between",
    "how many days between",
    "how long passed between",
    "how long between",
    "how much time passed between",
    "compare the",
    "compare",
    "what is the difference between",
    "did i",
    "what did i",
    "when did i",
    "which did i",
    "tell me about",
    "between",
    "both",
    "whether i",
    "whether",
    "was it",
];

pub fn extract_query_facets(query: &str) -> Vec<String> {
    let trimmed = query.trim().trim_end_matches(['?', '.', '!']);
    let word_count = trimmed.split_whitespace().count();
    if word_count < 6 {
        return Vec::new();
    }

    if let Some(choice_facets) = extract_comma_choice_facets(trimmed) {
        return choice_facets;
    }

    let lower = trimmed.to_lowercase();
    let mut raw_clauses: Vec<String> = Vec::new();

    if lower.len() == trimmed.len() {
        if let Some(between_idx) = lower.find(" between ") {
            let tail = &trimmed[between_idx + " between ".len()..];
            let tail_lower = tail.to_lowercase();
            if tail_lower.len() == tail.len() {
                if let Some(and_idx) = tail_lower.find(" and ") {
                    raw_clauses.push(tail[..and_idx].to_string());
                    raw_clauses.push(tail[and_idx + " and ".len()..].to_string());
                }
            }
        }
    }

    if raw_clauses.is_empty() {
        for sep in CLAUSE_SEPARATORS {
            if let Some(parts) = split_case_insensitive(trimmed, sep) {
                if parts.len() >= 2 {
                    let valid_parts: Vec<String> = parts
                        .into_iter()
                        .map(|p| clean_clause(&p))
                        .filter(|p| content_token_set(p).len() >= 2)
                        .collect();
                    if valid_parts.len() >= 2 {
                        raw_clauses = valid_parts;
                        break;
                    }
                }
            }
        }
    }

    if raw_clauses.len() < 2 {
        return Vec::new();
    }

    let mut facets: Vec<String> = Vec::new();
    let mut facet_tokens: Vec<HashSet<String>> = Vec::new();
    let full_tokens = content_token_set(trimmed);

    for clause in raw_clauses {
        let cleaned = clean_clause(&clause);
        let tokens = content_token_set(&cleaned);
        if tokens.len() < 2 {
            continue;
        }
        if !full_tokens.is_empty() && tokens.len() >= full_tokens.len() {
            continue;
        }
        let is_dup = facet_tokens.iter().any(|prev| {
            let inter = tokens.intersection(prev).count();
            let union = tokens.union(prev).count();
            union > 0 && (inter as f64) / (union as f64) >= 0.70
        });
        if is_dup {
            continue;
        }
        facet_tokens.push(tokens);
        facets.push(cleaned);
        if facets.len() >= MAX_FACETS {
            break;
        }
    }

    if facets.len() >= 2 {
        facets
    } else {
        Vec::new()
    }
}

fn extract_comma_choice_facets(trimmed: &str) -> Option<Vec<String>> {
    let comma_idx = trimmed.rfind(',')?;
    let stem = clean_clause(&trimmed[..comma_idx]);
    let options_part = trimmed[comma_idx + 1..].trim();
    let options = split_case_insensitive(options_part, " or ")?;
    if options.len() != 2 {
        return None;
    }

    let opt_a = clean_clause(&options[0]);
    let opt_b = clean_clause(&options[1]);
    let tok_a = content_token_set(&opt_a);
    let tok_b = content_token_set(&opt_b);
    if tok_a.is_empty() || tok_b.is_empty() || tok_a == tok_b {
        return None;
    }

    let stem_words: Vec<&str> = stem
        .split_whitespace()
        .filter(|w| {
            let clean = w
                .trim_matches([',', ':', ';', '"', '\'', '(', ')', '?', '.'])
                .to_lowercase();
            clean.len() >= 2 && !is_retrieval_stopword(&clean) && clean != "first"
        })
        .take(5)
        .collect();

    if stem_words.is_empty() {
        if tok_a.len() >= 2 && tok_b.len() >= 2 {
            return Some(vec![opt_a, opt_b]);
        }
        return None;
    }

    let prefix = stem_words.join(" ");
    Some(vec![
        format!("{prefix} {opt_a}"),
        format!("{prefix} {opt_b}"),
    ])
}

fn split_case_insensitive(text: &str, sep_lower: &str) -> Option<Vec<String>> {
    let lower = text.to_lowercase();
    if !lower.contains(sep_lower) {
        return None;
    }
    if lower.len() != text.len() {
        return Some(
            lower
                .split(sep_lower)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
        );
    }
    let mut parts = Vec::new();
    let mut start = 0usize;
    while let Some(rel) = lower[start..].find(sep_lower) {
        let split_at = start + rel;
        let piece = text[start..split_at].trim();
        if !piece.is_empty() {
            parts.push(piece.to_string());
        }
        start = split_at + sep_lower.len();
    }
    let tail = text[start..].trim();
    if !tail.is_empty() {
        parts.push(tail.to_string());
    }
    Some(parts)
}

fn clean_clause(clause: &str) -> String {
    let mut current = clause
        .trim()
        .trim_matches([',', ':', ';', '"', '\'', '(', ')', '?', '.'])
        .trim()
        .to_string();

    for _ in 0..3 {
        let lower = current.to_lowercase();
        let mut stripped = false;
        for prefix in BOILERPLATE_PREFIXES {
            if let Some(rest) = lower.strip_prefix(prefix) {
                let boundary_ok = rest.is_empty() || rest.starts_with([' ', ':', ',', '-', '?']);
                if boundary_ok {
                    let offset = prefix.len();
                    if current.is_char_boundary(offset) {
                        current = current[offset..]
                            .trim_start_matches([' ', ':', ',', '-', '?'])
                            .to_string();
                        stripped = true;
                        break;
                    }
                }
            }
        }
        if !stripped {
            break;
        }
    }

    current.trim().to_string()
}

fn content_token_set(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .map(str::to_lowercase)
        .filter(|t| t.len() >= 2 && !is_retrieval_stopword(t))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decomposes_between_and_comparison_queries() {
        let facets = extract_query_facets(
            "How many days passed between my visit to the dentist and my trip to Seattle?",
        );
        assert_eq!(facets.len(), 2);
        assert!(facets[0].to_lowercase().contains("dentist"));
        assert!(facets[1].to_lowercase().contains("seattle"));
    }

    #[test]
    fn decomposes_before_or_after_ordering_queries() {
        let facets =
            extract_query_facets("Did I finish reading Dune before or after buying my road bike?");
        assert_eq!(facets.len(), 2);
        assert!(facets[0].to_lowercase().contains("dune"));
        assert!(facets[1].to_lowercase().contains("road bike"));
    }

    #[test]
    fn decomposes_comma_choice_single_token_options_with_shared_context() {
        let facets =
            extract_query_facets("Which seeds were started first, the tomatoes or the marigolds?");
        assert_eq!(facets.len(), 2);
        assert!(facets[0].to_lowercase().contains("seeds"));
        assert!(facets[0].to_lowercase().contains("tomatoes"));
        assert!(facets[1].to_lowercase().contains("seeds"));
        assert!(facets[1].to_lowercase().contains("marigolds"));
    }

    #[test]
    fn leaves_simple_single_topic_queries_unsplit() {
        let facets = extract_query_facets("What is my favorite Thai restaurant?");
        assert!(facets.is_empty());
    }
}
