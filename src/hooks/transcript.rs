use serde_json::Value;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use crate::core::domain::{NewEvent, ScopeUri, VerificationStatus};
use crate::core::error::Result;
use crate::store::MemoryStore;

pub fn ingest_transcript_delta(
    store: &MemoryStore,
    transcript_path: &str,
    session_id: &str,
    scope_uri: &ScopeUri,
) -> Result<usize> {
    let mut file = File::open(transcript_path)?;
    let file_len = file.metadata()?.len();
    let mut cursor = store.get_transcript_cursor(transcript_path)?;
    if cursor > file_len {
        cursor = 0;
    }
    if cursor == file_len {
        return Ok(0);
    }

    file.seek(SeekFrom::Start(cursor))?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf)?;

    let last_newline = match buf.iter().rposition(|&b| b == b'\n') {
        Some(pos) => pos + 1,
        None => buf.len(),
    };
    let slice = &buf[..last_newline];
    let text = String::from_utf8_lossy(slice);

    let mut ingested = 0;
    let mut line_offset = cursor;
    for raw_line in text.split_inclusive('\n') {
        let current_offset = line_offset;
        line_offset += raw_line.len() as u64;
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((author, content, occurred_at)) = extract_transcript_entry(trimmed) {
            let idemp = format!("{session_id}:offset:{current_offset}");
            match store.append_event(NewEvent {
                session_id: session_id.to_string(),
                scope_uri: scope_uri.clone(),
                author_id: author,
                content_raw: content,
                occurred_at,
                verification_status: VerificationStatus::Unverified,
                idempotency_key: Some(idemp),
            }) {
                Ok(_) => ingested += 1,
                Err(err) => {
                    eprintln!(
                        "eling warning: failed to ingest transcript entry at offset {current_offset}: {err}"
                    );
                }
            }
        }
    }

    store.set_transcript_cursor(transcript_path, cursor + (last_newline as u64))?;
    Ok(ingested)
}

fn extract_transcript_entry(line: &str) -> Option<(String, String, Option<String>)> {
    let parsed: Value = serde_json::from_str(line).ok()?;
    let occurred_at = parsed
        .get("timestamp")
        .or_else(|| parsed.get("occurredAt"))
        .or_else(|| parsed.get("created_at"))
        .and_then(Value::as_str)
        .map(ToString::to_string);

    let role = parsed
        .get("role")
        .or_else(|| parsed.get("author"))
        .or_else(|| parsed.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_lowercase();

    let author = if role.contains("user") {
        "user".to_string()
    } else if role.contains("assistant") || role.contains("model") || role.contains("agent") {
        "assistant".to_string()
    } else {
        return None;
    };

    let content = parsed
        .get("content")
        .or_else(|| parsed.get("text"))
        .or_else(|| parsed.get("message"))
        .and_then(|v| match v {
            Value::String(s) => Some(s.trim().to_string()),
            Value::Array(parts) => {
                let joined: Vec<&str> = parts
                    .iter()
                    .filter_map(|p| p.get("text").and_then(Value::as_str))
                    .collect();
                if joined.is_empty() {
                    None
                } else {
                    Some(joined.join("\n").trim().to_string())
                }
            }
            _ => None,
        })?;

    let cleaned = sanitize_transcript_content(&content);
    if cleaned.is_empty() {
        return None;
    }

    Some((author, cleaned, occurred_at))
}

pub fn sanitize_transcript_content(raw: &str) -> String {
    let mut text = strip_xml_block(raw, "ADDITIONAL_METADATA");
    text = strip_xml_block(&text, "SYSTEM_MESSAGE");
    text = strip_xml_block(&text, "USER_SETTINGS_CHANGE");
    text = text
        .replace("<USER_REQUEST>", "")
        .replace("</USER_REQUEST>", "");
    let trimmed = text.trim();
    if trimmed.starts_with("[RETRIEVED EVIDENCE") || trimmed.starts_with("[ELING FAST-PATH]") {
        return String::new();
    }
    trimmed.to_string()
}

fn strip_xml_block(input: &str, tag: &str) -> String {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = input.to_string();
    while let Some(start) = out.find(&open) {
        if let Some(rel_end) = out[start..].find(&close) {
            let end = start + rel_end + close.len();
            out.replace_range(start..end, "");
        } else {
            out.truncate(start);
            break;
        }
    }
    out
}
