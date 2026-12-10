use std::fs;
use std::path::Path;

use eling::core::error::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum YamlConfigUpdate {
    Created,
    Updated,
    Unchanged,
    Removed,
}

pub(super) fn enable_hermes_provider(config_path: &Path) -> Result<YamlConfigUpdate> {
    if !config_path.exists() {
        if let Some(parent) = config_path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(config_path, "memory:\n  provider: \"eling\"\n")?;
        return Ok(YamlConfigUpdate::Created);
    }

    let existing = fs::read_to_string(config_path)?;
    let (updated, status) = set_memory_provider_yaml(&existing, "eling");
    if status != YamlConfigUpdate::Unchanged {
        fs::write(config_path, updated)?;
    }
    Ok(status)
}

pub(super) fn disable_hermes_provider(config_path: &Path) -> Result<YamlConfigUpdate> {
    if !config_path.exists() {
        return Ok(YamlConfigUpdate::Unchanged);
    }
    let existing = fs::read_to_string(config_path)?;
    let (updated, status) = remove_memory_provider_yaml(&existing, "eling");
    if status != YamlConfigUpdate::Unchanged {
        fs::write(config_path, updated)?;
    }
    Ok(status)
}

pub(super) fn set_memory_provider_yaml(input: &str, provider: &str) -> (String, YamlConfigUpdate) {
    let eol = if input.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = input.lines().map(ToString::to_string).collect();

    if let Some((mem_idx, inline_empty)) = find_top_level_memory(&lines) {
        if inline_empty {
            lines[mem_idx] = "memory:".to_string();
            lines.insert(mem_idx + 1, format!("  provider: \"{provider}\""));
            return (join_lines(&lines, eol), YamlConfigUpdate::Updated);
        }

        let block_end = find_block_end(&lines, mem_idx);
        let child_indent = detect_child_indent(&lines, mem_idx + 1, block_end).unwrap_or(2);

        for line in &mut lines[(mem_idx + 1)..block_end] {
            if let Some((indent, val)) = parse_provider_line(line) {
                if indent == child_indent {
                    if unquote_yaml(val).eq_ignore_ascii_case(provider) {
                        return (input.to_string(), YamlConfigUpdate::Unchanged);
                    }
                    let pad = " ".repeat(indent);
                    *line = format!("{pad}provider: \"{provider}\"");
                    return (join_lines(&lines, eol), YamlConfigUpdate::Updated);
                }
            }
        }

        let pad = " ".repeat(child_indent);
        lines.insert(mem_idx + 1, format!("{pad}provider: \"{provider}\""));
        return (join_lines(&lines, eol), YamlConfigUpdate::Updated);
    }

    if !lines.is_empty() && !lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.push(String::new());
    }
    lines.push("memory:".to_string());
    lines.push(format!("  provider: \"{provider}\""));
    (join_lines(&lines, eol), YamlConfigUpdate::Updated)
}

pub(super) fn remove_memory_provider_yaml(
    input: &str,
    provider: &str,
) -> (String, YamlConfigUpdate) {
    let eol = if input.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = input.lines().map(ToString::to_string).collect();

    let Some((mem_idx, inline_empty)) = find_top_level_memory(&lines) else {
        return (input.to_string(), YamlConfigUpdate::Unchanged);
    };
    if inline_empty {
        return (input.to_string(), YamlConfigUpdate::Unchanged);
    }

    let block_end = find_block_end(&lines, mem_idx);
    let child_indent = detect_child_indent(&lines, mem_idx + 1, block_end).unwrap_or(2);
    let mut remove_idx = None;
    for (offset, line) in lines[(mem_idx + 1)..block_end].iter().enumerate() {
        if let Some((indent, val)) = parse_provider_line(line) {
            if indent == child_indent && unquote_yaml(val).eq_ignore_ascii_case(provider) {
                remove_idx = Some(mem_idx + 1 + offset);
                break;
            }
        }
    }

    let Some(idx) = remove_idx else {
        return (input.to_string(), YamlConfigUpdate::Unchanged);
    };
    lines.remove(idx);

    let new_block_end = block_end - 1;
    let has_other_keys = lines[(mem_idx + 1)..new_block_end]
        .iter()
        .any(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'));
    if !has_other_keys {
        lines[mem_idx] = "memory: {}".to_string();
    }
    (join_lines(&lines, eol), YamlConfigUpdate::Removed)
}

fn find_top_level_memory(lines: &[String]) -> Option<(usize, bool)> {
    for (idx, line) in lines.iter().enumerate() {
        if line.starts_with(' ') || line.starts_with('\t') {
            continue;
        }
        let trimmed = strip_inline_comment(line).trim();
        if trimmed == "memory:" {
            return Some((idx, false));
        }
        if let Some(rest) = trimmed.strip_prefix("memory:") {
            let val = rest.trim();
            if val.is_empty() {
                return Some((idx, false));
            }
            if matches!(val, "{}" | "null" | "~") {
                return Some((idx, true));
            }
        }
    }
    None
}

fn find_block_end(lines: &[String], start_idx: usize) -> usize {
    for (idx, line) in lines.iter().enumerate().skip(start_idx + 1) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if leading_spaces(line) == 0 {
            return idx;
        }
    }
    lines.len()
}

fn detect_child_indent(lines: &[String], start: usize, end: usize) -> Option<usize> {
    for line in &lines[start..end] {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = leading_spaces(line);
        if indent > 0 {
            return Some(indent);
        }
    }
    None
}

fn parse_provider_line(line: &str) -> Option<(usize, &str)> {
    let indent = leading_spaces(line);
    if indent == 0 {
        return None;
    }
    let trimmed = strip_inline_comment(line.trim_start()).trim();
    let rest = trimmed.strip_prefix("provider:")?;
    Some((indent, rest.trim()))
}

fn strip_inline_comment(s: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    for (idx, ch) in s.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double => return &s[..idx],
            _ => {}
        }
    }
    s
}

fn unquote_yaml(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        &trimmed[1..(trimmed.len() - 1)]
    } else {
        trimmed
    }
}

fn leading_spaces(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ').count()
}

fn join_lines(lines: &[String], eol: &str) -> String {
    let mut out = lines.join(eol);
    out.push_str(eol);
    out
}
