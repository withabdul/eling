use std::collections::HashSet;

const RETRIEVAL_STOPWORDS: &[&str] = &[
    "a",
    "about",
    "actually",
    "ago",
    "all",
    "also",
    "am",
    "an",
    "and",
    "any",
    "anyone",
    "anything",
    "are",
    "as",
    "ask",
    "asked",
    "at",
    "be",
    "been",
    "being",
    "both",
    "but",
    "by",
    "can",
    "concerning",
    "could",
    "currently",
    "did",
    "do",
    "does",
    "doing",
    "done",
    "during",
    "each",
    "ever",
    "few",
    "for",
    "from",
    "get",
    "got",
    "had",
    "has",
    "have",
    "having",
    "he",
    "her",
    "here",
    "hers",
    "him",
    "his",
    "how",
    "i",
    "if",
    "in",
    "into",
    "is",
    "it",
    "its",
    "just",
    "know",
    "lately",
    "many",
    "me",
    "mention",
    "mentioned",
    "might",
    "more",
    "most",
    "much",
    "must",
    "my",
    "no",
    "not",
    "of",
    "off",
    "on",
    "once",
    "or",
    "other",
    "our",
    "ours",
    "out",
    "over",
    "own",
    "please",
    "really",
    "recall",
    "recently",
    "recommend",
    "recommendations",
    "regarding",
    "remember",
    "said",
    "same",
    "say",
    "saying",
    "she",
    "should",
    "so",
    "some",
    "someone",
    "something",
    "such",
    "suggest",
    "suggestions",
    "talk",
    "talked",
    "talking",
    "tell",
    "than",
    "that",
    "the",
    "their",
    "theirs",
    "them",
    "then",
    "there",
    "these",
    "they",
    "thing",
    "things",
    "think",
    "thinking",
    "this",
    "those",
    "thought",
    "through",
    "to",
    "told",
    "too",
    "under",
    "up",
    "us",
    "very",
    "was",
    "we",
    "were",
    "what",
    "when",
    "where",
    "whether",
    "which",
    "while",
    "who",
    "whom",
    "whose",
    "why",
    "will",
    "with",
    "would",
    "you",
    "your",
    "yours",
    "adalah",
    "akan",
    "aku",
    "apa",
    "apakah",
    "atau",
    "bagaimana",
    "belum",
    "bisa",
    "dan",
    "dari",
    "dengan",
    "di",
    "dimana",
    "ini",
    "itu",
    "kamu",
    "kapan",
    "ke",
    "kita",
    "pada",
    "saya",
    "siapa",
    "sudah",
    "tidak",
    "untuk",
    "yang",
];

pub fn is_retrieval_stopword(token: &str) -> bool {
    RETRIEVAL_STOPWORDS.contains(&token)
}

pub fn build_safe_fts_query(raw: &str) -> Option<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut filtered: Vec<String> = Vec::new();
    let mut fallback: Vec<String> = Vec::new();

    for raw_tok in raw.split(|c: char| !c.is_alphanumeric() && c != '_') {
        let trimmed = raw_tok.trim();
        if trimmed.len() < 2 {
            continue;
        }
        let lower = trimmed.to_lowercase();
        let escaped = format!("\"{}\"", trimmed.replace('"', ""));
        if fallback.len() < 16 && !fallback.contains(&escaped) {
            fallback.push(escaped.clone());
        }
        if is_retrieval_stopword(&lower) {
            continue;
        }
        if seen.insert(lower) {
            filtered.push(escaped);
            if filtered.len() >= 32 {
                break;
            }
        }
    }

    let chosen = if filtered.is_empty() {
        fallback
    } else {
        filtered
    };
    if chosen.is_empty() {
        None
    } else {
        Some(chosen.join(" OR "))
    }
}

pub fn build_phrase_fts_query(raw: &str) -> Option<String> {
    let mut phrases: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for quoted in extract_quoted_spans(raw) {
        let words: Vec<String> = quoted
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .map(|w| w.trim().to_lowercase())
            .filter(|w| w.len() >= 2)
            .collect();
        if words.len() >= 2 && words.len() <= 6 {
            let key = words.join(" ");
            if seen.insert(key.clone()) {
                phrases.push(format!("\"{}\"", key.replace('"', "")));
                if phrases.len() >= 14 {
                    return Some(phrases.join(" OR "));
                }
            }
        }
    }

    for segment in raw.split([',', '.', '?', '!', ';', ':', '(', ')']) {
        let mut prev_content: Option<String> = None;
        for tok in segment.split(|c: char| !c.is_alphanumeric() && c != '_') {
            let trimmed = tok.trim();
            if trimmed.len() < 2 {
                prev_content = None;
                continue;
            }
            let lower = trimmed.to_lowercase();
            if is_retrieval_stopword(&lower) {
                prev_content = None;
                continue;
            }
            if let Some(prev) = prev_content.take() {
                if prev != lower {
                    let key = format!("{prev} {lower}");
                    if seen.insert(key) {
                        phrases.push(format!(
                            "\"{} {}\"",
                            prev.replace('"', ""),
                            lower.replace('"', "")
                        ));
                        if phrases.len() >= 14 {
                            return Some(phrases.join(" OR "));
                        }
                    }
                }
            }
            prev_content = Some(lower);
        }
    }

    if phrases.is_empty() {
        None
    } else {
        Some(phrases.join(" OR "))
    }
}

pub fn extract_quoted_spans(raw: &str) -> Vec<String> {
    let mut spans = Vec::new();
    for quote_char in ['"', '\''] {
        let chars: Vec<(usize, char)> = raw.char_indices().collect();
        let mut i = 0;
        while i < chars.len() {
            if chars[i].1 == quote_char {
                let prev_is_alnum = i > 0 && chars[i - 1].1.is_alphanumeric();
                if !prev_is_alnum {
                    let start_byte = chars[i].0 + quote_char.len_utf8();
                    let mut j = i + 1;
                    while j < chars.len() {
                        let next_is_alnum = j + 1 < chars.len() && chars[j + 1].1.is_alphanumeric();
                        if chars[j].1 == quote_char && !next_is_alnum {
                            let inner = raw[start_byte..chars[j].0].trim();
                            if inner.len() >= 3 && inner.len() <= 80 {
                                spans.push(inner.to_string());
                            }
                            i = j;
                            break;
                        }
                        j += 1;
                    }
                }
            }
            i += 1;
        }
    }
    spans
}

pub(super) fn matches_literal_or_glob(haystack: &str, pattern: &str, case_sensitive: bool) -> bool {
    let (h, p) = if case_sensitive {
        (haystack.to_string(), pattern.to_string())
    } else {
        (haystack.to_lowercase(), pattern.to_lowercase())
    };
    if !p.contains('*') {
        return h.contains(&p);
    }
    let parts: Vec<&str> = p.split('*').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return true;
    }
    let mut cursor = 0;
    for part in parts {
        let Some(pos) = h[cursor..].find(part) else {
            return false;
        };
        cursor += pos + part.len();
    }
    true
}
