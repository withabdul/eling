use super::scanner::{
    is_already_redacted, is_placeholder_value, is_token_boundary_before, SpanReplacement,
};
use super::tokens::has_secret_character_mix;
use super::{RedactionConfig, RedactionKind};

const CREDENTIAL_URL_SCHEMES: &[&str] = &[
    "postgresql",
    "postgres",
    "mysql",
    "mariadb",
    "rediss",
    "redis",
    "mongodb+srv",
    "mongodb",
    "amqps",
    "amqp",
    "mssql",
    "sqlserver",
    "clickhouse",
    "nats",
    "smtps",
    "smtp",
    "ftps",
    "ftp",
    "https",
    "http",
    "wss",
    "ws",
];

pub(super) fn find_private_key_spans(text: &str, config: &RedactionConfig) -> Vec<SpanReplacement> {
    let mut spans = Vec::new();
    let mut cursor = 0usize;

    while let Some(rel_start) = text[cursor..].find("-----BEGIN ") {
        let start = cursor + rel_start;
        let header_search_start = start + "-----BEGIN ".len();
        let Some(rel_header_end) = text[header_search_start..].find("-----") else {
            break;
        };
        let label = &text[header_search_start..header_search_start + rel_header_end];
        if label.len() > 64 || !label.contains("PRIVATE KEY") {
            cursor = header_search_start + rel_header_end + 5;
            continue;
        }
        let end_marker = format!("-----END {label}-----");
        let body_start = header_search_start + rel_header_end + 5;
        let end = match text[body_start..].find(&end_marker) {
            Some(rel_end) => body_start + rel_end + end_marker.len(),
            None => find_truncated_pem_end(text, body_start),
        };
        let matched = &text[start..end];
        if !config.is_value_allowed(matched) {
            spans.push(SpanReplacement {
                start,
                end,
                kind: RedactionKind::PrivateKey,
            });
        }
        cursor = end;
    }

    spans
}

fn find_truncated_pem_end(text: &str, body_start: usize) -> usize {
    let mut end = body_start;
    let rest = &text[body_start..];
    for (offset, ch) in rest.char_indices() {
        if matches!(ch, '"' | '\'' | '`') {
            break;
        }
        end = body_start + offset + ch.len_utf8();
    }
    end
}

pub(super) fn find_connection_string_spans(
    text: &str,
    config: &RedactionConfig,
) -> Vec<SpanReplacement> {
    let mut spans = Vec::new();
    let bytes = text.as_bytes();
    let mut search_from = 0usize;

    while let Some(rel_sep) = text[search_from..].find("://") {
        let sep_pos = search_from + rel_sep;
        search_from = sep_pos + 3;

        let scheme_start = scan_scheme_start(bytes, sep_pos);
        let scheme = &text[scheme_start..sep_pos];
        if !CREDENTIAL_URL_SCHEMES
            .iter()
            .any(|s| s.eq_ignore_ascii_case(scheme))
        {
            continue;
        }

        let auth_start = sep_pos + 3;
        let mut auth_end = auth_start;
        while auth_end < bytes.len()
            && !matches!(
                bytes[auth_end],
                b'/' | b'?'
                    | b'#'
                    | b' '
                    | b'\t'
                    | b'\r'
                    | b'\n'
                    | b'"'
                    | b'\''
                    | b'`'
                    | b')'
                    | b'>'
                    | b';'
            )
        {
            auth_end += 1;
        }
        let authority = &text[auth_start..auth_end];
        let Some(at_rel) = authority.rfind('@') else {
            continue;
        };
        let userinfo = &authority[..at_rel];
        let Some(colon_rel) = userinfo.find(':') else {
            continue;
        };
        let pass_start = auth_start + colon_rel + 1;
        let pass_end = auth_start + at_rel;
        if pass_start >= pass_end {
            continue;
        }
        let password = &text[pass_start..pass_end];
        if is_placeholder_value(password) || config.is_value_allowed(password) {
            continue;
        }
        spans.push(SpanReplacement {
            start: pass_start,
            end: pass_end,
            kind: RedactionKind::ConnectionString,
        });
    }

    spans
}

fn scan_scheme_start(bytes: &[u8], sep_pos: usize) -> usize {
    let mut start = sep_pos;
    while start > 0 {
        let b = bytes[start - 1];
        if b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.') {
            start -= 1;
        } else {
            break;
        }
    }
    start
}

pub(super) fn find_auth_header_spans(text: &str, config: &RedactionConfig) -> Vec<SpanReplacement> {
    let mut spans = Vec::new();
    let bytes = text.as_bytes();
    let lower = text.to_ascii_lowercase();
    let lower_bytes = lower.as_bytes();

    scan_scheme_header_tokens(
        text,
        bytes,
        lower_bytes,
        "bearer",
        false,
        config,
        &mut spans,
    );
    scan_scheme_header_tokens(text, bytes, lower_bytes, "basic", true, config, &mut spans);
    scan_named_header_tokens(text, bytes, lower_bytes, config, &mut spans);

    spans
}

fn scan_scheme_header_tokens(
    text: &str,
    bytes: &[u8],
    lower_bytes: &[u8],
    scheme: &str,
    require_header_context: bool,
    config: &RedactionConfig,
    spans: &mut Vec<SpanReplacement>,
) {
    let needle = scheme.as_bytes();
    let mut i = 0usize;
    while i + needle.len() < lower_bytes.len() {
        if &lower_bytes[i..i + needle.len()] == needle
            && is_token_boundary_before(bytes, i)
            && bytes[i + needle.len()].is_ascii_whitespace()
            && !matches!(bytes[i + needle.len()], b'\r' | b'\n')
        {
            if require_header_context && !has_auth_header_prefix(lower_bytes, i) {
                i += needle.len();
                continue;
            }
            let mut val_start = i + needle.len();
            while val_start < bytes.len() && matches!(bytes[val_start], b' ' | b'\t') {
                val_start += 1;
            }
            let val_end = scan_header_token_end(bytes, val_start);
            let value = &text[val_start..val_end];
            if is_valid_auth_token(value, scheme == "basic") && !config.is_value_allowed(value) {
                spans.push(SpanReplacement {
                    start: val_start,
                    end: val_end,
                    kind: RedactionKind::AuthHeader,
                });
                i = val_end;
                continue;
            }
        }
        i += 1;
    }
}

fn has_auth_header_prefix(lower_bytes: &[u8], scheme_pos: usize) -> bool {
    let mut j = scheme_pos;
    while j > 0 && matches!(lower_bytes[j - 1], b' ' | b'\t') {
        j -= 1;
    }
    if j == 0 || !matches!(lower_bytes[j - 1], b':' | b'=') {
        return false;
    }
    j -= 1;
    while j > 0 && matches!(lower_bytes[j - 1], b' ' | b'\t' | b'"' | b'\'') {
        j -= 1;
    }
    let key_end = j;
    while j > 0
        && (lower_bytes[j - 1].is_ascii_alphanumeric() || matches!(lower_bytes[j - 1], b'-' | b'_'))
    {
        j -= 1;
    }
    let key = std::str::from_utf8(&lower_bytes[j..key_end]).unwrap_or("");
    matches!(
        key,
        "authorization" | "proxy-authorization" | "proxy_authorization"
    )
}

fn scan_named_header_tokens(
    text: &str,
    bytes: &[u8],
    lower_bytes: &[u8],
    config: &RedactionConfig,
    spans: &mut Vec<SpanReplacement>,
) {
    const HEADERS: &[&str] = &[
        "x-api-key",
        "x-auth-token",
        "x-access-token",
        "x-secret-key",
        "api-key",
        "authorization",
    ];

    for &header in HEADERS {
        let needle = header.as_bytes();
        let mut i = 0usize;
        while i + needle.len() < lower_bytes.len() {
            if &lower_bytes[i..i + needle.len()] == needle && is_token_boundary_before(bytes, i) {
                let mut pos = i + needle.len();
                while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t' | b'"' | b'\'') {
                    pos += 1;
                }
                if pos < bytes.len() && bytes[pos] == b':' {
                    pos += 1;
                    while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
                        pos += 1;
                    }
                    let quote = if pos < bytes.len() && matches!(bytes[pos], b'"' | b'\'') {
                        let q = bytes[pos];
                        pos += 1;
                        Some(q)
                    } else {
                        None
                    };

                    if header == "authorization" {
                        let rest_lower = &lower_bytes[pos..];
                        if let Some(scheme_len) = match_auth_subscheme(rest_lower) {
                            pos += scheme_len;
                            while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t') {
                                pos += 1;
                            }
                        } else {
                            i += needle.len();
                            continue;
                        }
                    }

                    let val_start = pos;
                    let val_end = match quote {
                        Some(q) => scan_until_quote_or_eol(bytes, val_start, q),
                        None => scan_header_token_end(bytes, val_start),
                    };
                    let value = &text[val_start..val_end];
                    if is_valid_auth_token(value, false) && !config.is_value_allowed(value) {
                        spans.push(SpanReplacement {
                            start: val_start,
                            end: val_end,
                            kind: RedactionKind::AuthHeader,
                        });
                        i = val_end;
                        continue;
                    }
                }
            }
            i += 1;
        }
    }
}

fn match_auth_subscheme(rest_lower: &[u8]) -> Option<usize> {
    for scheme in ["token", "apikey", "api-key", "pat"] {
        let sb = scheme.as_bytes();
        if rest_lower.len() > sb.len()
            && &rest_lower[..sb.len()] == sb
            && matches!(rest_lower[sb.len()], b' ' | b'\t')
        {
            return Some(sb.len());
        }
    }
    None
}

fn scan_until_quote_or_eol(bytes: &[u8], start: usize, quote: u8) -> usize {
    let mut end = start;
    while end < bytes.len() && bytes[end] != quote && !matches!(bytes[end], b'\r' | b'\n') {
        end += 1;
    }
    end
}

fn scan_header_token_end(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < bytes.len() {
        let b = bytes[end];
        if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'~' | b'+' | b'/' | b'=')
        {
            end += 1;
        } else {
            break;
        }
    }
    while end > start && matches!(bytes[end - 1], b'.' | b',' | b';') {
        end -= 1;
    }
    end
}

fn is_valid_auth_token(value: &str, is_basic: bool) -> bool {
    if value.len() < 12 || is_placeholder_value(value) || is_already_redacted(value) {
        return false;
    }
    if is_basic {
        let all_b64 = value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_'));
        if !all_b64 {
            return false;
        }
    }
    has_secret_character_mix(value)
}
