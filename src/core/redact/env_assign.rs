use super::keys::is_sensitive_key;
use super::scanner::{is_already_redacted, is_placeholder_value, SpanReplacement};
use super::{RedactionConfig, RedactionKind};

const CODE_PREFIXES: &[&str] = &[
    "self.",
    "this.",
    "req.",
    "res.",
    "cfg.",
    "config.",
    "ctx.",
    "env.",
    "process.env.",
    "os.environ",
    "input.",
    "args.",
    "params.",
    "opts.",
    "options.",
    "state.",
    "store.",
];

const TYPE_OR_PROSE_WORDS: &[&str] = &[
    "string",
    "str",
    "number",
    "boolean",
    "bool",
    "integer",
    "usize",
    "isize",
    "bytes",
    "object",
    "unknown",
    "option",
    "result",
    "required",
    "optional",
    "missing",
    "invalid",
    "expired",
    "failed",
    "configured",
    "enabled",
    "disabled",
    "present",
    "absent",
    "unchanged",
    "masked",
    "hidden",
    "stored",
    "loaded",
    "bearer",
    "basic",
];

pub(super) fn find_env_secret_spans(text: &str, config: &RedactionConfig) -> Vec<SpanReplacement> {
    let mut spans = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let sep = bytes[i];
        if (sep != b'=' && sep != b':') || !is_assignment_separator(bytes, i, sep) {
            i += 1;
            continue;
        }
        let Some((raw_key, key_was_quoted)) = extract_key_before(text, bytes, i) else {
            i += 1;
            continue;
        };
        let normalized_key = normalize_key_name(raw_key);
        if normalized_key.is_empty()
            || config.is_key_allowed(&normalized_key)
            || !is_sensitive_key(&normalized_key)
        {
            i += 1;
            continue;
        }
        let Some((val_start, val_end, was_quoted)) = extract_value_after(bytes, i + 1, sep) else {
            i += 1;
            continue;
        };
        let value = &text[val_start..val_end];
        if should_redact_assigned_value(
            &normalized_key,
            value,
            sep,
            was_quoted,
            key_was_quoted,
            config,
        ) {
            spans.push(SpanReplacement {
                start: val_start,
                end: val_end,
                kind: RedactionKind::EnvSecret,
            });
            i = val_end;
            continue;
        }
        i += 1;
    }

    spans
}

fn is_assignment_separator(bytes: &[u8], pos: usize, sep: u8) -> bool {
    let prev = pos.checked_sub(1).map(|p| bytes[p]);
    let next = bytes.get(pos + 1).copied();
    if sep == b'=' {
        return !matches!(prev, Some(b'=' | b'!' | b'<' | b'>'))
            && !matches!(next, Some(b'=' | b'>'));
    }
    if prev == Some(b':') || next == Some(b':') || bytes.get(pos + 1..pos + 3) == Some(b"//") {
        return false;
    }
    matches!(next, Some(b' ' | b'\t' | b'"' | b'\''))
}

fn extract_key_before<'a>(text: &'a str, bytes: &[u8], sep_pos: usize) -> Option<(&'a str, bool)> {
    let mut end = sep_pos;
    while end > 0 && matches!(bytes[end - 1], b' ' | b'\t') {
        end -= 1;
    }
    if end == 0 {
        return None;
    }

    let (quote_char, was_quoted) = if matches!(bytes[end - 1], b'"' | b'\'') {
        let q = bytes[end - 1];
        end -= 1;
        (Some(q), true)
    } else {
        (None, false)
    };

    let mut start = end;
    while start > 0 {
        let b = bytes[start - 1];
        if let Some(q) = quote_char {
            if b == q {
                break;
            }
            if matches!(b, b'\r' | b'\n') {
                return None;
            }
            start -= 1;
        } else if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'$' | b':') {
            start -= 1;
        } else {
            break;
        }
    }

    if start == end {
        return None;
    }
    if let Some(q) = quote_char {
        if start == 0 || bytes[start - 1] != q {
            return None;
        }
    }
    let raw = &text[start..end];
    if raw.contains(char::is_whitespace) {
        return None;
    }
    Some((raw, was_quoted))
}

fn normalize_key_name(raw_key: &str) -> String {
    let trimmed = raw_key.trim();
    let without_ps = trimmed
        .strip_prefix("$env:")
        .or_else(|| trimmed.strip_prefix("$ENV:"))
        .unwrap_or(trimmed);
    without_ps.trim_start_matches('-').to_ascii_lowercase()
}

fn extract_value_after(
    bytes: &[u8],
    start_after_sep: usize,
    sep: u8,
) -> Option<(usize, usize, bool)> {
    let mut pos = start_after_sep;
    while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
        pos += 1;
    }
    if pos >= bytes.len() || matches!(bytes[pos], b'\r' | b'\n') {
        return None;
    }

    if matches!(bytes[pos], b'"' | b'\'') {
        let quote = bytes[pos];
        let val_start = pos + 1;
        let mut val_end = val_start;
        while val_end < bytes.len() {
            let b = bytes[val_end];
            if b == b'\\' && val_end + 1 < bytes.len() {
                val_end += 2;
                continue;
            }
            if b == quote || matches!(b, b'\r' | b'\n') {
                break;
            }
            val_end += 1;
        }
        return (val_start < val_end).then_some((val_start, val_end, true));
    }

    let val_start = pos;
    let mut val_end = val_start;
    while val_end < bytes.len() {
        let b = bytes[val_end];
        if b.is_ascii_whitespace()
            || matches!(b, b';' | b'|' | b'&' | b',' | b'}' | b']' | b')' | b'`')
            || (sep == b':' && matches!(b, b'"' | b'\''))
        {
            break;
        }
        val_end += 1;
    }
    while val_end > val_start && matches!(bytes[val_end - 1], b'.' | b',' | b';') {
        val_end -= 1;
    }
    (val_start < val_end).then_some((val_start, val_end, false))
}

fn should_redact_assigned_value(
    key: &str,
    value: &str,
    sep: u8,
    was_quoted: bool,
    key_was_quoted: bool,
    config: &RedactionConfig,
) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || is_already_redacted(trimmed)
        || is_placeholder_value(trimmed)
        || config.is_value_allowed(trimmed)
        || looks_like_code_expression(trimmed)
    {
        return false;
    }
    if is_url_key(key) && trimmed.contains("://") && !trimmed.contains('@') {
        return false;
    }
    if sep == b':' && !was_quoted {
        let lower = trimmed.to_ascii_lowercase();
        if trimmed.len() < 6 || TYPE_OR_PROSE_WORDS.contains(&lower.as_str()) {
            return false;
        }
        if !key_was_quoted
            && is_ambiguous_prose_key(key)
            && (!has_non_alpha_or_mixed(trimmed) || is_upper_snake_identifier(trimmed))
        {
            return false;
        }
    } else if (!was_quoted && trimmed.len() < 4) || (was_quoted && trimmed.len() < 3) {
        return false;
    }
    true
}

fn is_url_key(key: &str) -> bool {
    matches!(
        key,
        "database_url" | "db_url" | "dsn" | "connection_string" | "conn_str"
    ) || key.ends_with("_dsn")
        || key.ends_with("_url")
}

fn is_ambiguous_prose_key(key: &str) -> bool {
    matches!(key, "token" | "secret" | "password" | "pass" | "credential")
}

fn has_non_alpha_or_mixed(value: &str) -> bool {
    let has_digit = value.bytes().any(|b| b.is_ascii_digit());
    let has_upper = value.bytes().any(|b| b.is_ascii_uppercase());
    let has_lower = value.bytes().any(|b| b.is_ascii_lowercase());
    let has_sym = value.bytes().any(|b| {
        matches!(
            b,
            b'_' | b'-' | b'+' | b'/' | b'=' | b'.' | b'!' | b'@' | b'#' | b'$'
        )
    });
    has_digit || (has_upper && has_lower) || has_sym
}

fn is_upper_snake_identifier(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_uppercase()
        && bytes.contains(&b'_')
        && !bytes.ends_with(b"_")
        && bytes
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_')
}

fn looks_like_code_expression(value: &str) -> bool {
    if value.starts_with('&')
        || value.starts_with('*')
        || value.contains("::")
        || value.contains("=>")
        || value.contains('(')
        || value.contains(')')
        || value.contains('<')
        || value.contains('>')
        || value.contains('[')
    {
        return true;
    }
    CODE_PREFIXES.iter().any(|p| value.starts_with(p))
}
