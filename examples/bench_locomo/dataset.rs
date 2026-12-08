use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use eling::core::error::{ElingError, Result};

#[derive(Debug, Clone)]
pub(crate) struct LocomoTurn {
    pub(crate) speaker: String,
    pub(crate) text: String,
    pub(crate) blip_caption: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct LocomoSession {
    pub(crate) session_num: usize,
    pub(crate) session_id: String,
    pub(crate) date_iso: Option<String>,
    pub(crate) turns: Vec<LocomoTurn>,
}

#[derive(Debug, Clone)]
pub(crate) struct LocomoQa {
    pub(crate) question: String,
    pub(crate) category: u8,
    pub(crate) evidence: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct LocomoSample {
    pub(crate) sample_id: String,
    pub(crate) sessions: Vec<LocomoSession>,
    pub(crate) dia_to_session: HashMap<String, String>,
    pub(crate) qa: Vec<LocomoQa>,
}

#[derive(Debug, Deserialize)]
struct RawTurn {
    #[serde(default)]
    dia_id: String,
    #[serde(default)]
    speaker: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    blip_caption: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawQa {
    #[serde(default)]
    question: String,
    #[serde(default, deserialize_with = "deserialize_category")]
    category: u8,
    #[serde(default)]
    evidence: Vec<String>,
}

fn deserialize_category<'de, D>(deserializer: D) -> std::result::Result<u8, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let v = Value::deserialize(deserializer)?;
    Ok(match v {
        Value::Number(n) => n.as_u64().unwrap_or(0) as u8,
        Value::String(s) => s.trim().parse::<u8>().unwrap_or(0),
        _ => 0,
    })
}

pub(crate) fn load_locomo_samples(path: &Path) -> Result<Vec<LocomoSample>> {
    let raw_text = fs::read_to_string(path)?;
    let root: Vec<Value> = serde_json::from_str(&raw_text)?;
    let mut samples = Vec::with_capacity(root.len());

    for (idx, item) in root.into_iter().enumerate() {
        let obj = item.as_object().ok_or_else(|| {
            ElingError::InvalidInput(format!("sample {idx} is not a JSON object"))
        })?;
        let sample_id = obj
            .get("sample_id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("sample_{idx}"));

        let conv = obj
            .get("conversation")
            .and_then(Value::as_object)
            .ok_or_else(|| {
                ElingError::InvalidInput(format!("sample {sample_id} missing conversation object"))
            })?;

        let mut sessions: Vec<LocomoSession> = Vec::new();
        let mut dia_to_session: HashMap<String, String> = HashMap::new();

        for (key, val) in conv {
            let Some(num_str) = key.strip_prefix("session_") else {
                continue;
            };
            if !num_str.bytes().all(|b| b.is_ascii_digit()) || num_str.is_empty() {
                continue;
            }
            let Ok(session_num) = num_str.parse::<usize>() else {
                continue;
            };
            let Some(arr) = val.as_array() else {
                continue;
            };
            let date_key = format!("session_{session_num}_date_time");
            let date_iso = conv
                .get(&date_key)
                .and_then(Value::as_str)
                .and_then(parse_locomo_date);

            let session_id = format!("session_{session_num}");
            let mut turns = Vec::with_capacity(arr.len());
            for raw_turn_val in arr {
                let raw_turn: RawTurn = serde_json::from_value(raw_turn_val.clone())?;
                if !raw_turn.dia_id.trim().is_empty() {
                    dia_to_session.insert(raw_turn.dia_id.trim().to_string(), session_id.clone());
                }
                turns.push(LocomoTurn {
                    speaker: raw_turn.speaker,
                    text: raw_turn.text,
                    blip_caption: raw_turn.blip_caption,
                });
            }

            sessions.push(LocomoSession {
                session_num,
                session_id,
                date_iso,
                turns,
            });
        }
        sessions.sort_by_key(|s| s.session_num);

        let raw_qa_list = obj
            .get("qa")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut qa = Vec::with_capacity(raw_qa_list.len());
        for raw_qa_val in raw_qa_list {
            let parsed: RawQa = serde_json::from_value(raw_qa_val)?;
            qa.push(LocomoQa {
                question: parsed.question,
                category: parsed.category,
                evidence: parsed.evidence,
            });
        }

        samples.push(LocomoSample {
            sample_id,
            sessions,
            dia_to_session,
            qa,
        });
    }

    Ok(samples)
}

pub(crate) fn category_label(category: u8) -> String {
    match category {
        1 => "multi-hop".to_string(),
        2 => "temporal".to_string(),
        3 => "open-domain".to_string(),
        4 => "single-hop".to_string(),
        5 => "adversarial".to_string(),
        other => format!("category-{other}"),
    }
}

pub(crate) fn format_session_content(session: &LocomoSession) -> String {
    let mut out = String::new();
    if let Some(ref ts) = session.date_iso {
        let _ = writeln!(&mut out, "[{ts}]");
    }
    for turn in &session.turns {
        let text = turn.text.trim();
        let caption = turn
            .blip_caption
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty());
        if text.is_empty() && caption.is_none() {
            continue;
        }
        let speaker = if turn.speaker.trim().is_empty() {
            "Speaker"
        } else {
            turn.speaker.trim()
        };
        match (text.is_empty(), caption) {
            (false, Some(cap)) => {
                let _ = writeln!(&mut out, "{speaker}: {text} [Image: {cap}]");
            }
            (false, None) => {
                let _ = writeln!(&mut out, "{speaker}: {text}");
            }
            (true, Some(cap)) => {
                let _ = writeln!(&mut out, "{speaker}: [Image: {cap}]");
            }
            (true, None) => {}
        }
    }
    out.trim().to_string()
}

pub(crate) fn resolve_evidence_sessions(
    evidence: &[String],
    dia_to_session: &HashMap<String, String>,
) -> Vec<String> {
    let mut sessions = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for entry in evidence {
        for chunk in entry.split([';', ',']) {
            for token in chunk.split_whitespace() {
                let cleaned = token.trim_matches(['(', ')', '[', ']', '.', '"', '\'']);
                if cleaned.is_empty() {
                    continue;
                }
                let resolved = dia_to_session
                    .get(cleaned)
                    .cloned()
                    .or_else(|| parse_dia_id_session_fallback(cleaned));
                if let Some(sid) = resolved {
                    if seen.insert(sid.clone()) {
                        sessions.push(sid);
                    }
                }
            }
        }
    }
    sessions
}

fn parse_dia_id_session_fallback(dia_id: &str) -> Option<String> {
    let rest = dia_id.strip_prefix('D').or_else(|| dia_id.strip_prefix('d'))?;
    let (session_part, _) = rest.split_once(':')?;
    if session_part.is_empty() || !session_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num = session_part.parse::<usize>().ok()?;
    Some(format!("session_{num}"))
}

pub(crate) fn parse_locomo_date(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_lowercase();
    let (time_part, date_part) = match lower.find(" on ") {
        Some(idx) => (Some(trimmed[..idx].trim()), trimmed[idx + 4..].trim()),
        None => (None, trimmed),
    };

    let (hour, minute) = match time_part {
        Some(t) => parse_time_12h(t).unwrap_or((0, 0)),
        None => (0, 0),
    };

    let tokens: Vec<String> = date_part
        .split_whitespace()
        .map(|tok| tok.trim_matches([',', '.']).to_string())
        .filter(|tok| !tok.is_empty())
        .collect();
    if tokens.len() < 3 {
        return None;
    }

    let (day, month, year) = if let Some(m) = parse_month_name(&tokens[1]) {
        (
            tokens[0].parse::<u32>().ok()?,
            m,
            tokens[2].parse::<u32>().ok()?,
        )
    } else if let Some(m) = parse_month_name(&tokens[0]) {
        (
            tokens[1].parse::<u32>().ok()?,
            m,
            tokens[2].parse::<u32>().ok()?,
        )
    } else {
        return None;
    };

    if !(1..=31).contains(&day) || !(1900..=2100).contains(&year) {
        return None;
    }
    Some(format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:00Z"))
}

fn parse_time_12h(raw: &str) -> Option<(u32, u32)> {
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    let hm = tokens.first()?;
    let (h_str, m_str) = hm.split_once(':')?;
    let mut hour = h_str.parse::<u32>().ok()?;
    let minute = m_str.parse::<u32>().ok()?;
    if minute > 59 || hour > 23 {
        return None;
    }
    if let Some(meridiem) = tokens.get(1) {
        match meridiem.to_lowercase().trim_matches('.') {
            "pm" if hour < 12 => hour += 12,
            "am" if hour == 12 => hour = 0,
            _ => {}
        }
    }
    Some((hour, minute))
}

fn parse_month_name(tok: &str) -> Option<u32> {
    match tok.to_lowercase().as_str() {
        "jan" | "january" => Some(1),
        "feb" | "february" => Some(2),
        "mar" | "march" => Some(3),
        "apr" | "april" => Some(4),
        "may" => Some(5),
        "jun" | "june" => Some(6),
        "jul" | "july" => Some(7),
        "aug" | "august" => Some(8),
        "sep" | "sept" | "september" => Some(9),
        "oct" | "october" => Some(10),
        "nov" | "november" => Some(11),
        "dec" | "december" => Some(12),
        _ => None,
    }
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
