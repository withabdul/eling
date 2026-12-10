use serde_json::Value;

use crate::core::redact::RedactionConfig;

pub(super) fn format_tool_failure_receipt_with_redaction(
    tool_name: &str,
    args: Option<&Value>,
    err_str: &str,
    redaction: &RedactionConfig,
) -> String {
    let target = args
        .and_then(|v| {
            v.get("CommandLine")
                .or_else(|| v.get("command"))
                .or_else(|| v.get("cmd"))
                .or_else(|| v.get("Path"))
                .or_else(|| v.get("path"))
        })
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            let masked = redaction.redact(s).text;
            masked
                .replace(['\r', '\n'], " ")
                .chars()
                .take(160)
                .collect::<String>()
        });
    let masked_err = redaction.redact(err_str).text;
    let clean_err: String = masked_err
        .replace(['\r', '\n'], " ")
        .chars()
        .take(160)
        .collect();
    match target {
        Some(t) => format!("Tool failure ({tool_name}): {t} | error: {clean_err}"),
        None => format!("Tool failure ({tool_name}): error: {clean_err}"),
    }
}

fn is_shell_tool_name(tool_name: &str) -> bool {
    matches!(
        tool_name.to_lowercase().as_str(),
        "run_command"
            | "bash"
            | "shell"
            | "shell_command"
            | "exec_command"
            | "execute_command"
            | "terminal"
    )
}

#[cfg(test)]
pub(super) fn format_tool_receipt(tool_name: &str, args: Option<&Value>) -> Option<String> {
    format_tool_receipt_with_redaction(tool_name, args, &RedactionConfig::default())
}

pub(super) fn format_tool_receipt_with_redaction(
    tool_name: &str,
    args: Option<&Value>,
    redaction: &RedactionConfig,
) -> Option<String> {
    if !is_shell_tool_name(tool_name) {
        return None;
    }
    let cmd = args
        .and_then(|v| {
            v.get("CommandLine")
                .or_else(|| v.get("command"))
                .or_else(|| v.get("cmd"))
                .or_else(|| v.get("script"))
        })
        .and_then(Value::as_str)?
        .trim();
    if cmd.is_empty() || cmd.lines().count() > 4 {
        return None;
    }
    if !command_has_verification_verb(cmd) {
        return None;
    }
    let masked = redaction.redact(cmd).text;
    let compact: String = masked
        .replace(['\r', '\n'], " ")
        .chars()
        .take(240)
        .collect();
    Some(format!("Verified command succeeded: {compact}"))
}

fn command_has_verification_verb(cmd: &str) -> bool {
    split_shell_segments(cmd)
        .into_iter()
        .any(segment_is_verification_command)
}

fn split_shell_segments(cmd: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut start = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let bytes = cmd.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\'' && !in_double {
            in_single = !in_single;
            i += 1;
            continue;
        }
        if b == b'"' && !in_single {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if !in_single && !in_double {
            let is_double_sep = i + 1 < bytes.len()
                && ((b == b'&' && bytes[i + 1] == b'&') || (b == b'|' && bytes[i + 1] == b'|'));
            let is_single_sep = matches!(b, b';' | b'|' | b'\n' | b'\r');
            if is_double_sep || is_single_sep {
                let seg = cmd[start..i].trim();
                if !seg.is_empty() {
                    segments.push(seg);
                }
                i += if is_double_sep { 2 } else { 1 };
                start = i;
                continue;
            }
        }
        i += 1;
    }
    let tail = cmd[start..].trim();
    if !tail.is_empty() {
        segments.push(tail);
    }
    segments
}

fn segment_is_verification_command(segment: &str) -> bool {
    let tokens: Vec<&str> = segment.split_whitespace().collect();
    if tokens.is_empty() {
        return false;
    }
    let mut idx = 0usize;
    while idx < tokens.len() {
        let tok = tokens[idx];
        if tok.starts_with("$env:") {
            return false;
        }
        if tok.contains('=') && !tok.starts_with('-') {
            idx += 1;
            continue;
        }
        let norm = normalize_exe_name(tok);
        if matches!(
            norm.as_str(),
            "rtk" | "npx" | "bunx" | "uv" | "env" | "sudo" | "time" | "exec"
        ) {
            idx += 1;
            continue;
        }
        break;
    }
    let Some(raw_exe) = tokens.get(idx) else {
        return false;
    };
    let exe = normalize_exe_name(raw_exe);
    let rest = &tokens[idx + 1..];
    let arg1 = rest.first().map(|s| s.to_lowercase());
    let arg2 = rest.get(1).map(|s| s.to_lowercase());

    if matches!(
        exe.as_str(),
        "pytest"
            | "jest"
            | "vitest"
            | "tsc"
            | "eslint"
            | "ruff"
            | "mypy"
            | "clippy-driver"
            | "cargo-clippy"
    ) {
        return true;
    }
    if exe == "rustfmt" {
        return rest.contains(&"--check");
    }
    if exe == "cargo" {
        return matches!(arg1.as_deref(), Some("test" | "clippy" | "check" | "build"))
            || (arg1.as_deref() == Some("fmt") && rest.contains(&"--check"));
    }
    if matches!(exe.as_str(), "bun" | "npm" | "pnpm" | "yarn") {
        let sub = if arg1.as_deref() == Some("run") {
            arg2.as_deref()
        } else {
            arg1.as_deref()
        };
        return matches!(
            sub,
            Some("test" | "tests" | "build" | "lint" | "typecheck" | "check")
        );
    }
    if exe == "go" {
        return matches!(arg1.as_deref(), Some("test" | "build" | "vet"));
    }
    if matches!(exe.as_str(), "python" | "python3") {
        return arg1.as_deref() == Some("-m")
            && matches!(
                arg2.as_deref(),
                Some("pytest" | "unittest" | "mypy" | "ruff")
            );
    }
    false
}

fn normalize_exe_name(token: &str) -> String {
    let trimmed = token.trim_matches(|c| c == '"' || c == '\'');
    let base = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed)
        .to_lowercase();
    base.strip_suffix(".exe")
        .or_else(|| base.strip_suffix(".cmd"))
        .or_else(|| base.strip_suffix(".bat"))
        .unwrap_or(&base)
        .to_string()
}
