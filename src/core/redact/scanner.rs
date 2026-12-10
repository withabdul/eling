use std::cmp::Reverse;
use std::collections::BTreeMap;

use super::env_assign::find_env_secret_spans;
use super::patterns::{
    find_auth_header_spans, find_connection_string_spans, find_private_key_spans,
};
use super::tokens::{find_api_key_spans, find_jwt_spans};
use super::{RedactionConfig, RedactionKind, RedactionOutcome};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SpanReplacement {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) kind: RedactionKind,
}

pub(super) fn scan_and_redact(input: &str, config: &RedactionConfig) -> RedactionOutcome {
    if !config.enabled || input.is_empty() {
        return RedactionOutcome::unchanged(input);
    }

    let mut current = input.to_string();
    let mut total_replacements = 0usize;
    let mut counts_by_kind: BTreeMap<String, usize> = BTreeMap::new();

    if config.is_kind_enabled(RedactionKind::PrivateKey) {
        let spans = find_private_key_spans(&current, config);
        total_replacements += apply_spans(&mut current, spans, &mut counts_by_kind);
    }

    if config.is_kind_enabled(RedactionKind::ConnectionString) {
        let spans = find_connection_string_spans(&current, config);
        total_replacements += apply_spans(&mut current, spans, &mut counts_by_kind);
    }

    if config.is_kind_enabled(RedactionKind::AuthHeader) {
        let spans = find_auth_header_spans(&current, config);
        total_replacements += apply_spans(&mut current, spans, &mut counts_by_kind);
    }

    if config.is_kind_enabled(RedactionKind::Jwt) {
        let spans = find_jwt_spans(&current, config);
        total_replacements += apply_spans(&mut current, spans, &mut counts_by_kind);
    }

    if config.is_kind_enabled(RedactionKind::ApiKey) {
        let spans = find_api_key_spans(&current, config);
        total_replacements += apply_spans(&mut current, spans, &mut counts_by_kind);
    }

    if config.is_kind_enabled(RedactionKind::EnvSecret) {
        let spans = find_env_secret_spans(&current, config);
        total_replacements += apply_spans(&mut current, spans, &mut counts_by_kind);
    }

    RedactionOutcome {
        text: current,
        total_replacements,
        counts_by_kind,
    }
}

fn apply_spans(
    text: &mut String,
    mut spans: Vec<SpanReplacement>,
    counts: &mut BTreeMap<String, usize>,
) -> usize {
    if spans.is_empty() {
        return 0;
    }
    spans.sort_by_key(|s| (s.start, Reverse(s.end)));

    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    let mut applied = 0usize;

    for span in spans {
        if span.start < cursor || span.start >= span.end || span.end > text.len() {
            continue;
        }
        if !text.is_char_boundary(span.start) || !text.is_char_boundary(span.end) {
            continue;
        }
        out.push_str(&text[cursor..span.start]);
        out.push_str(span.kind.placeholder());
        cursor = span.end;
        applied += 1;
        *counts.entry(span.kind.as_str().to_string()).or_insert(0) += 1;
    }

    if applied == 0 {
        return 0;
    }

    out.push_str(&text[cursor..]);
    *text = out;
    applied
}

pub(super) fn is_already_redacted(value: &str) -> bool {
    value.contains("[REDACTED:")
}

pub(super) fn is_placeholder_value(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() || is_already_redacted(trimmed) {
        return true;
    }
    if trimmed.starts_with("${")
        || trimmed.starts_with("$env:")
        || (trimmed.starts_with('$')
            && trimmed.len() > 1
            && trimmed[1..]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        || (trimmed.starts_with('%') && trimmed.ends_with('%') && trimmed.len() >= 3)
        || (trimmed.starts_with('<') && trimmed.ends_with('>') && trimmed.len() >= 3)
        || (trimmed.starts_with("{{") && trimmed.ends_with("}}"))
    {
        return true;
    }
    if trimmed
        .bytes()
        .all(|b| matches!(b, b'*' | b'.' | b'x' | b'X' | b'#' | b'-' | b'_'))
    {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "true"
            | "false"
            | "yes"
            | "no"
            | "on"
            | "off"
            | "null"
            | "none"
            | "nil"
            | "undefined"
            | "empty"
            | "changeme"
            | "change_me"
            | "change-me"
            | "replace_me"
            | "replace-me"
            | "placeholder"
            | "example"
            | "dummy"
            | "fake"
            | "test"
            | "testing"
            | "sample"
            | "password"
            | "passwd"
            | "pass"
            | "secret"
            | "token"
            | "apikey"
            | "api_key"
            | "api-key"
            | "your_api_key"
            | "your-api-key"
            | "your_secret"
            | "your-secret"
            | "your_password"
            | "your-password"
            | "your_token"
            | "your-token"
            | "redacted"
    ) || lower.starts_with("your_")
        || lower.starts_with("your-")
        || lower.starts_with("example_")
        || lower.starts_with("example-")
        || lower.starts_with("dummy_")
        || lower.starts_with("dummy-")
}

pub(super) fn is_token_boundary_before(bytes: &[u8], pos: usize) -> bool {
    if pos == 0 {
        return true;
    }
    let prev = bytes[pos - 1];
    !(prev.is_ascii_alphanumeric() || prev == b'_')
}

pub(super) fn is_token_boundary_after(bytes: &[u8], pos: usize) -> bool {
    if pos >= bytes.len() {
        return true;
    }
    let next = bytes[pos];
    !(next.is_ascii_alphanumeric() || next == b'_')
}
