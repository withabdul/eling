use serde::Deserialize;
use std::fmt::Write as _;

#[derive(Debug, Deserialize)]
pub(crate) struct LongMemCase {
    pub(crate) question_id: String,
    pub(crate) question_type: String,
    pub(crate) question: String,
    pub(crate) question_date: String,
    pub(crate) haystack_dates: Vec<String>,
    pub(crate) haystack_session_ids: Vec<String>,
    pub(crate) haystack_sessions: Vec<Vec<LongMemTurn>>,
    pub(crate) answer_session_ids: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_answer")]
    pub(crate) answer: String,
}

fn deserialize_answer<'de, D>(deserializer: D) -> std::result::Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let v = serde_json::Value::deserialize(deserializer)?;
    Ok(match v {
        serde_json::Value::String(s) => s,
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    })
}

#[derive(Debug, Deserialize)]
pub(crate) struct LongMemTurn {
    pub(crate) role: String,
    pub(crate) content: String,
}

pub(crate) fn format_session_content(date_iso: Option<&str>, turns: &[LongMemTurn]) -> String {
    let mut out = String::new();
    if let Some(ts) = date_iso {
        let _ = writeln!(&mut out, "[{ts}]");
    }
    for turn in turns {
        let text = turn.content.trim();
        if text.is_empty() {
            continue;
        }
        let role_lower = turn.role.to_lowercase();
        let role = match role_lower.as_str() {
            "user" => "User",
            "assistant" => "Assistant",
            other => other,
        };
        let _ = writeln!(&mut out, "{role}: {text}");
    }
    out.trim().to_string()
}

pub(crate) fn parse_longmem_date(raw: &str, default_secs: &str) -> Option<String> {
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    let date_tok = tokens.first()?;
    let date_parts: Vec<&str> = date_tok.split('/').collect();
    if date_parts.len() != 3 {
        return None;
    }
    let (y, m, d) = (date_parts[0], date_parts[1], date_parts[2]);
    if y.len() != 4
        || m.len() != 2
        || d.len() != 2
        || !y.bytes().all(|b| b.is_ascii_digit())
        || !m.bytes().all(|b| b.is_ascii_digit())
        || !d.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let time_tok = tokens.iter().rev().find(|t| t.contains(':'));
    let (hh, mm, ss) = match time_tok {
        Some(t) => {
            let parts: Vec<&str> = t.split(':').collect();
            if parts.len() >= 2
                && parts[0].len() == 2
                && parts[1].len() == 2
                && parts[0].bytes().all(|b| b.is_ascii_digit())
                && parts[1].bytes().all(|b| b.is_ascii_digit())
            {
                let sec = parts
                    .get(2)
                    .filter(|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit()))
                    .copied()
                    .unwrap_or(default_secs);
                (parts[0], parts[1], sec)
            } else {
                ("00", "00", default_secs)
            }
        }
        None => ("00", "00", default_secs),
    };
    Some(format!("{y}-{m}-{d}T{hh}:{mm}:{ss}Z"))
}

pub(crate) fn truncate_utf8(text: &str, max_chars: usize) -> &str {
    if max_chars == 0 {
        return "";
    }
    match text.char_indices().nth(max_chars) {
        Some((byte_idx, _)) => &text[..byte_idx],
        None => text,
    }
}

pub(crate) fn format_dims_tag(dims: Option<usize>) -> String {
    match dims {
        Some(d) => d.to_string(),
        None => "full".to_string(),
    }
}
