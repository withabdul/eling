use std::collections::HashSet;

const SYNONYM_GROUPS: &[&[&str]] = &[
    &[
        "database",
        "db",
        "sqlite",
        "postgres",
        "postgresql",
        "cockroachdb",
    ],
    &["auth", "oauth", "jwt", "login", "token", "session"],
    &[
        "deploy",
        "deployment",
        "release",
        "ci",
        "build",
        "staging",
        "production",
    ],
    &[
        "error",
        "failure",
        "failed",
        "bug",
        "crash",
        "gagal",
        "kesalahan",
    ],
    &["rule", "rules", "aturan", "prefer", "preference", "suka"],
    &["port", "host", "endpoint", "url", "upstream", "proxy"],
    &["test", "tests", "clippy", "lint", "check", "verify"],
    &[
        "vector",
        "embedding",
        "semantic",
        "onnx",
        "ollama",
        "matryoshka",
    ],
    &["theme", "dark", "light", "editor", "keybindings"],
    &["region", "cluster", "singapore", "tokyo", "server"],
];

pub fn expand_query_terms(query: &str) -> Option<String> {
    let mut base_tokens: HashSet<String> = HashSet::new();
    let mut extra_terms: Vec<String> = Vec::new();
    let mut seen_extra: HashSet<String> = HashSet::new();

    for raw in query.split_whitespace() {
        let lower = raw
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
            .to_lowercase();
        if lower.len() >= 2 {
            base_tokens.insert(lower);
        }
        for split in split_identifier(raw) {
            if split.len() >= 2 && !base_tokens.contains(&split) && seen_extra.insert(split.clone())
            {
                extra_terms.push(split);
            }
        }
    }

    for token in &base_tokens {
        for group in SYNONYM_GROUPS {
            if group.contains(&token.as_str()) {
                for &syn in *group {
                    if !base_tokens.contains(syn) && seen_extra.insert(syn.to_string()) {
                        extra_terms.push(syn.to_string());
                    }
                }
            }
        }
    }

    if extra_terms.is_empty() {
        return None;
    }

    extra_terms.truncate(10);
    let mut combined: Vec<String> = base_tokens.into_iter().collect();
    combined.sort();
    combined.extend(extra_terms);
    Some(combined.join(" "))
}

pub fn token_coverage_score(query: &str, text: &str) -> f64 {
    let query_tokens: HashSet<String> = query
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .map(str::to_lowercase)
        .filter(|t| t.len() >= 2)
        .collect();
    if query_tokens.is_empty() {
        return 0.0;
    }
    let text_lower = text.to_lowercase();
    let hits = query_tokens
        .iter()
        .filter(|tok| text_lower.contains(tok.as_str()))
        .count();
    (hits as f64) / (query_tokens.len() as f64)
}

fn split_identifier(token: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut prev_is_lower = false;

    for ch in token.chars() {
        if ch == '_' || ch == '-' || ch == '/' || ch == '.' || ch == ':' {
            if !current.is_empty() {
                parts.push(current.to_lowercase());
                current.clear();
            }
            prev_is_lower = false;
            continue;
        }
        if ch.is_uppercase() && prev_is_lower && !current.is_empty() {
            parts.push(current.to_lowercase());
            current.clear();
        }
        if ch.is_alphanumeric() {
            current.push(ch);
            prev_is_lower = ch.is_lowercase();
        }
    }
    if !current.is_empty() {
        parts.push(current.to_lowercase());
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_query_terms_splits_identifiers_and_adds_synonyms() {
        let expanded = expand_query_terms("AuthService db").expect("expansion generated");
        assert!(expanded.contains("auth"));
        assert!(expanded.contains("service"));
        assert!(expanded.contains("database"));
        assert!(expanded.contains("sqlite"));
    }

    #[test]
    fn token_coverage_score_measures_query_overlap() {
        let full = token_coverage_score("sqlite wal", "SQLite WAL mode enabled");
        let half = token_coverage_score("sqlite wal", "SQLite storage");
        assert!((full - 1.0).abs() < 1e-6);
        assert!((half - 0.5).abs() < 1e-6);
    }
}
