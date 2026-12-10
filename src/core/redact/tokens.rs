use super::scanner::{
    is_placeholder_value, is_token_boundary_after, is_token_boundary_before, SpanReplacement,
};
use super::{RedactionConfig, RedactionKind};

struct ProviderRule {
    prefix: &'static str,
    min_suffix_len: usize,
    allow_dash: bool,
    allow_underscore: bool,
    allow_dot: bool,
    require_mixed_or_digit: bool,
}

const fn rule(
    prefix: &'static str,
    min_suffix_len: usize,
    allow_dash: bool,
    allow_underscore: bool,
    allow_dot: bool,
    require_mixed_or_digit: bool,
) -> ProviderRule {
    ProviderRule {
        prefix,
        min_suffix_len,
        allow_dash,
        allow_underscore,
        allow_dot,
        require_mixed_or_digit,
    }
}

const PROVIDER_RULES: &[ProviderRule] = &[
    rule("sk-proj-", 20, true, true, false, false),
    rule("sk-svcacct-", 20, true, true, false, false),
    rule("sk-ant-", 20, true, true, false, false),
    rule("sk-or-v1-", 20, true, true, false, false),
    rule("sk_live_", 16, false, false, false, false),
    rule("sk_test_", 16, false, false, false, false),
    rule("rk_live_", 16, false, false, false, false),
    rule("pk_live_", 16, false, false, false, false),
    rule("sk-", 20, true, true, false, true),
    rule("github_pat_", 30, false, true, false, false),
    rule("ghp_", 30, false, false, false, false),
    rule("gho_", 30, false, false, false, false),
    rule("ghu_", 30, false, false, false, false),
    rule("ghs_", 30, false, false, false, false),
    rule("ghr_", 30, false, false, false, false),
    rule("glpat-", 20, true, true, false, false),
    rule("AKIA", 16, false, false, false, false),
    rule("ASIA", 16, false, false, false, false),
    rule("AIza", 35, true, true, false, false),
    rule("xoxb-", 20, true, false, false, false),
    rule("xoxp-", 20, true, false, false, false),
    rule("xoxa-", 20, true, false, false, false),
    rule("xoxr-", 20, true, false, false, false),
    rule("xapp-", 20, true, false, false, false),
    rule("hf_", 20, false, false, false, true),
    rule("gsk_", 20, false, false, false, false),
    rule("pplx-", 20, false, false, false, false),
    rule("npm_", 30, false, false, false, false),
    rule("pypi-", 30, true, true, false, false),
    rule("SG.", 36, true, true, true, false),
    rule("xai-", 20, false, false, false, false),
];

pub(super) fn find_jwt_spans(text: &str, config: &RedactionConfig) -> Vec<SpanReplacement> {
    let mut spans = Vec::new();
    let bytes = text.as_bytes();
    let mut search_from = 0usize;

    while let Some(rel) = text[search_from..].find("eyJ") {
        let start = search_from + rel;
        search_from = start + 3;
        if !is_token_boundary_before(bytes, start) {
            continue;
        }
        let seg1_end = scan_base64url(bytes, start);
        if seg1_end - start < 10 || seg1_end >= bytes.len() || bytes[seg1_end] != b'.' {
            continue;
        }
        let seg2_start = seg1_end + 1;
        if !text[seg2_start..].starts_with("eyJ") {
            continue;
        }
        let seg2_end = scan_base64url(bytes, seg2_start);
        if seg2_end - seg2_start < 10 || seg2_end >= bytes.len() || bytes[seg2_end] != b'.' {
            continue;
        }
        let seg3_start = seg2_end + 1;
        let seg3_end = scan_base64url(bytes, seg3_start);
        if seg3_end - seg3_start < 16 || !is_token_boundary_after(bytes, seg3_end) {
            continue;
        }
        let token = &text[start..seg3_end];
        if !config.is_value_allowed(token) {
            spans.push(SpanReplacement {
                start,
                end: seg3_end,
                kind: RedactionKind::Jwt,
            });
            search_from = seg3_end;
        }
    }

    spans
}

fn scan_base64url(bytes: &[u8], start: usize) -> usize {
    let mut pos = start;
    while pos < bytes.len()
        && (bytes[pos].is_ascii_alphanumeric() || matches!(bytes[pos], b'-' | b'_' | b'='))
    {
        pos += 1;
    }
    pos
}

pub(super) fn find_api_key_spans(text: &str, config: &RedactionConfig) -> Vec<SpanReplacement> {
    let mut spans = Vec::new();
    let bytes = text.as_bytes();

    for rule in PROVIDER_RULES {
        let mut search_from = 0usize;
        while let Some(rel) = text[search_from..].find(rule.prefix) {
            let start = search_from + rel;
            search_from = start + rule.prefix.len();
            if !is_token_boundary_before(bytes, start) {
                continue;
            }
            let suffix_start = start + rule.prefix.len();
            let mut end = suffix_start;
            while end < bytes.len() {
                let b = bytes[end];
                let allowed = b.is_ascii_alphanumeric()
                    || (rule.allow_dash && b == b'-')
                    || (rule.allow_underscore && b == b'_')
                    || (rule.allow_dot && b == b'.');
                if allowed {
                    end += 1;
                } else {
                    break;
                }
            }
            while end > suffix_start && matches!(bytes[end - 1], b'.' | b'-') {
                end -= 1;
            }
            let suffix_len = end - suffix_start;
            if suffix_len < rule.min_suffix_len {
                continue;
            }
            if matches!(rule.prefix, "AKIA" | "ASIA")
                && (suffix_len != 16
                    || !bytes[suffix_start..end]
                        .iter()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()))
            {
                continue;
            }
            if rule.prefix == "SG." && !text[suffix_start..end].contains('.') {
                continue;
            }
            if !is_token_boundary_after(bytes, end) {
                continue;
            }
            let full = &text[start..end];
            let suffix = &text[suffix_start..end];
            if rule.require_mixed_or_digit && !has_secret_character_mix(suffix) {
                continue;
            }
            if is_placeholder_value(full) || config.is_value_allowed(full) {
                continue;
            }
            spans.push(SpanReplacement {
                start,
                end,
                kind: RedactionKind::ApiKey,
            });
            search_from = end;
        }
    }

    spans
}

pub(super) fn has_secret_character_mix(value: &str) -> bool {
    let mut has_digit = false;
    let mut has_upper = false;
    let mut has_lower = false;
    let mut has_punct = false;
    for b in value.bytes() {
        if b.is_ascii_digit() {
            has_digit = true;
        } else if b.is_ascii_uppercase() {
            has_upper = true;
        } else if b.is_ascii_lowercase() {
            has_lower = true;
        } else if matches!(b, b'+' | b'/' | b'=' | b'_' | b'.' | b'-') {
            has_punct = true;
        }
    }
    has_digit || (has_upper && has_lower) || (has_punct && (has_upper || has_digit))
}
