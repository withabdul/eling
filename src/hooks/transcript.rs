use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use crate::core::domain::{ActorRole, NewEvent, ScopeUri, VerificationStatus};
use crate::core::error::Result;
use crate::store::MemoryStore;

pub fn ingest_transcript_delta(
    store: &MemoryStore,
    transcript_path: &str,
    session_id: &str,
    scope_uri: &ScopeUri,
) -> Result<usize> {
    ingest_transcript_delta_with_author(store, transcript_path, session_id, scope_uri, "me")
}

pub fn ingest_transcript_delta_with_author(
    store: &MemoryStore,
    transcript_path: &str,
    session_id: &str,
    scope_uri: &ScopeUri,
    user_author_id: &str,
) -> Result<usize> {
    let cursor = store.get_transcript_cursor(transcript_path)?;
    let Some(delta) = read_transcript_delta(transcript_path, cursor)? else {
        return Ok(0);
    };
    let mut ingested = 0;
    for entry in &delta.entries {
        match append_transcript_entry(store, entry, session_id, scope_uri, user_author_id) {
            Ok(()) => ingested += 1,
            Err(err) => eprintln!(
                "eling warning: failed to ingest transcript entry at offset {}: {err}",
                entry.offset
            ),
        }
    }
    store.set_transcript_cursor(transcript_path, delta.next_cursor)?;
    Ok(ingested)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptEntry {
    pub offset: u64,
    pub actor_role: ActorRole,
    pub content: String,
    #[serde(default)]
    pub occurred_at: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct TranscriptDelta {
    pub(crate) entries: Vec<TranscriptEntry>,
    pub(crate) next_cursor: u64,
}

pub(crate) fn read_transcript_delta(
    transcript_path: &str,
    stored_cursor: u64,
) -> Result<Option<TranscriptDelta>> {
    let mut file = File::open(transcript_path)?;
    let file_len = file.metadata()?.len();
    let cursor = if stored_cursor > file_len {
        0
    } else {
        stored_cursor
    };
    if cursor == file_len {
        return Ok(None);
    }

    file.seek(SeekFrom::Start(cursor))?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf)?;

    let last_newline = match buf.iter().rposition(|&b| b == b'\n') {
        Some(pos) => pos + 1,
        None if serde_json::from_slice::<Value>(&buf).is_err() => return Ok(None),
        None => buf.len(),
    };

    let mut entries = Vec::new();
    let mut line_offset = cursor;
    for raw_bytes in buf[..last_newline].split_inclusive(|&b| b == b'\n') {
        let offset = line_offset;
        line_offset += raw_bytes.len() as u64;
        let raw_line = String::from_utf8_lossy(raw_bytes);
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((actor_role, content, occurred_at)) = extract_transcript_entry(trimmed) {
            entries.push(TranscriptEntry {
                offset,
                actor_role,
                content,
                occurred_at,
            });
        }
    }

    Ok(Some(TranscriptDelta {
        entries,
        next_cursor: cursor + (last_newline as u64),
    }))
}

pub(crate) fn append_uploaded_transcript(
    store: &MemoryStore,
    entries: &[TranscriptEntry],
    session_id: &str,
    scope_uri: &ScopeUri,
    user_author_id: &str,
) -> Result<usize> {
    let mut ingested = 0;
    for entry in entries {
        if !entry.content.trim().is_empty() {
            append_transcript_entry(store, entry, session_id, scope_uri, user_author_id)?;
            ingested += 1;
        }
    }
    Ok(ingested)
}

fn append_transcript_entry(
    store: &MemoryStore,
    entry: &TranscriptEntry,
    session_id: &str,
    scope_uri: &ScopeUri,
    user_author_id: &str,
) -> Result<()> {
    let author_id = match entry.actor_role {
        ActorRole::User => user_author_id.trim(),
        other => other.as_str(),
    };
    store.append_event(NewEvent {
        session_id: session_id.to_string(),
        scope_uri: scope_uri.clone(),
        author_id: author_id.to_string(),
        actor_role: entry.actor_role,
        content_raw: entry.content.clone(),
        occurred_at: entry.occurred_at.clone(),
        verification_status: VerificationStatus::Unverified,
        idempotency_key: Some(format!("{session_id}:offset:{}", entry.offset)),
    })?;
    Ok(())
}

fn extract_transcript_entry(line: &str) -> Option<(ActorRole, String, Option<String>)> {
    let parsed: Value = serde_json::from_str(line).ok()?;
    let occurred_at = parsed
        .get("timestamp")
        .or_else(|| parsed.get("occurredAt"))
        .or_else(|| parsed.get("created_at"))
        .and_then(Value::as_str)
        .map(ToString::to_string);

    let record = codex_message_payload(&parsed).unwrap_or(&parsed);
    let role = record
        .get("role")
        .or_else(|| record.get("author"))
        .or_else(|| record.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_lowercase();

    let actor_role = if role.contains("user") {
        ActorRole::User
    } else if role.contains("assistant") || role.contains("model") || role.contains("agent") {
        ActorRole::Assistant
    } else {
        return None;
    };

    let content = record
        .get("content")
        .or_else(|| record.get("text"))
        .or_else(|| record.get("message"))
        .and_then(extract_message_text)?;

    let cleaned = sanitize_transcript_content(&content);
    if cleaned.is_empty() {
        return None;
    }

    Some((actor_role, cleaned, occurred_at))
}

fn codex_message_payload(parsed: &Value) -> Option<&Value> {
    let payload = parsed.get("payload")?;
    let is_message = parsed.get("type").and_then(Value::as_str) == Some("response_item")
        && payload.get("type").and_then(Value::as_str) == Some("message");
    is_message.then_some(payload)
}

fn extract_message_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.trim().to_string()),
        Value::Array(parts) => {
            let joined: Vec<&str> = parts
                .iter()
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .filter(|text| !is_harness_injected_text(text))
                .collect();
            (!joined.is_empty()).then(|| joined.join("\n").trim().to_string())
        }
        Value::Object(message) => message.get("content").and_then(extract_message_text),
        _ => None,
    }
}

fn is_harness_injected_text(text: &str) -> bool {
    const INJECTED_PREFIXES: &[&str] = &[
        "# AGENTS.md instructions for ",
        "<environment_context>",
        "<recommended_plugins>",
        "<turn_aborted>",
        "<user_action>",
    ];
    let trimmed = text.trim_start();
    INJECTED_PREFIXES
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
}

pub fn sanitize_transcript_content(raw: &str) -> String {
    let mut text = strip_xml_block(raw, "ADDITIONAL_METADATA");
    text = strip_xml_block(&text, "SYSTEM_MESSAGE");
    text = strip_xml_block(&text, "USER_SETTINGS_CHANGE");
    text = text
        .replace("<USER_REQUEST>", "")
        .replace("</USER_REQUEST>", "")
        .replace("<user_query>", "")
        .replace("</user_query>", "");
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
            break;
        }
    }
    out
}
