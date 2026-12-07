use chrono::Duration;
use std::collections::HashSet;

use crate::core::domain::{parse_iso8601, ActorRole, ItemType, MemoryEvent};
use crate::core::error::Result;
use crate::core::governance::detect_poisoning_pattern;
use crate::http::llm::{ExtractedCandidate, LlmConsolidationClient};

const MIN_ADMISSION_CHARS: usize = 16;
const MIN_ADMISSION_WORDS: usize = 4;
const MIN_MEANINGFUL_TOKENS: usize = 3;
const PURE_QUESTION_MAX_CHARS: usize = 160;
const EPHEMERAL_COMMAND_MAX_CHARS: usize = 120;
const SUBSTANTIVE_NOTE_MIN_CHARS: usize = 140;

pub struct HeuristicConsolidator;

impl LlmConsolidationClient for HeuristicConsolidator {
    fn extract_items(&self, events: &[MemoryEvent]) -> Result<Vec<ExtractedCandidate>> {
        let mut items = Vec::new();
        for event in events {
            if event.actor_role == ActorRole::ToolError
                || event.author_id == "tool_error"
                || is_routine_tool_event(event)
                || !passes_admission_gate(&event.content_raw)
            {
                continue;
            }
            let anchored = anchor_relative_dates(&event.content_raw, &event.occurred_at);
            let lower = anchored.to_lowercase();
            let item_type = classify_event_heuristically(event, &lower);
            if item_type == ItemType::EpisodicNote
                && !is_salient_episodic_note(&anchored, event.verification_status.is_verified())
            {
                continue;
            }
            let supersedes_hint = if matches!(
                item_type,
                ItemType::StandingRule | ItemType::Preference | ItemType::SemanticFact
            ) {
                Some(anchored.clone())
            } else {
                None
            };
            let entities = extract_simple_entities(&anchored);
            items.push(ExtractedCandidate {
                item_type,
                content: anchored,
                source_event_ids: vec![event.id.clone()],
                valid_from: Some(event.occurred_at.clone()),
                supersedes_hint,
                confidence: if event.verification_status.is_verified() {
                    0.95
                } else {
                    0.75
                },
                entities,
            });
        }
        Ok(items)
    }
}

pub fn is_routine_tool_receipt(content: &str) -> bool {
    let lower = content.trim().to_lowercase();
    lower.starts_with("verified command succeeded:")
        || (lower.starts_with("[folded ") && lower.contains("verified command succeeded:"))
}

fn is_routine_tool_event(event: &MemoryEvent) -> bool {
    (event.actor_role == ActorRole::Tool || event.author_id == "tool")
        && is_routine_tool_receipt(&event.content_raw)
}

pub fn passes_admission_gate(content: &str) -> bool {
    let trimmed = content.trim();
    if trimmed.is_empty() || is_routine_tool_receipt(trimmed) {
        return false;
    }
    if trimmed.chars().count() < MIN_ADMISSION_CHARS {
        return false;
    }
    if trimmed.split_whitespace().count() < MIN_ADMISSION_WORDS {
        return false;
    }
    let lower = trimmed.to_lowercase();
    if detect_poisoning_pattern(trimmed).is_some() || has_durable_classification_cue(&lower) {
        return true;
    }
    if count_meaningful_tokens(&lower) < MIN_MEANINGFUL_TOKENS {
        return false;
    }
    if trimmed.chars().count() <= PURE_QUESTION_MAX_CHARS && is_pure_question(trimmed, &lower) {
        return false;
    }
    if trimmed.chars().count() <= EPHEMERAL_COMMAND_MAX_CHARS
        && !has_path_or_url(trimmed)
        && is_ephemeral_command(&lower)
    {
        return false;
    }
    true
}

pub fn is_salient_episodic_note(content: &str, verified: bool) -> bool {
    let trimmed = content.trim();
    if is_routine_tool_receipt(trimmed) || !passes_admission_gate(trimmed) {
        return false;
    }
    if verified || trimmed.chars().count() >= SUBSTANTIVE_NOTE_MIN_CHARS {
        return true;
    }
    let lower = trimmed.to_lowercase();
    has_durable_classification_cue(&lower)
        || has_path_or_url(trimmed)
        || has_date_anchor(trimmed)
        || has_domain_anchor(&lower)
        || has_mid_sentence_named_entity(trimmed)
}

pub fn anchor_relative_dates(content: &str, occurred_at: &str) -> String {
    let Some(base_dt) = parse_iso8601(occurred_at) else {
        return content.to_string();
    };
    let today = base_dt.format("%Y-%m-%d").to_string();
    let yesterday = (base_dt - Duration::days(1)).format("%Y-%m-%d").to_string();
    let tomorrow = (base_dt + Duration::days(1)).format("%Y-%m-%d").to_string();

    let mut out = content.to_string();
    let lower = out.to_lowercase();
    if (lower.contains("yesterday") || lower.contains("kemarin")) && !out.contains(&yesterday) {
        out.push_str(&format!(" [ref:yesterday={yesterday}]"));
    }
    if (lower.contains("today") || lower.contains("hari ini")) && !out.contains(&today) {
        out.push_str(&format!(" [ref:today={today}]"));
    }
    if (lower.contains("tomorrow") || lower.contains("besok")) && !out.contains(&tomorrow) {
        out.push_str(&format!(" [ref:tomorrow={tomorrow}]"));
    }
    out
}

fn has_durable_classification_cue(lower: &str) -> bool {
    is_standing_rule_cue(lower)
        || is_preference_cue(lower)
        || is_semantic_fact_cue(lower)
        || (!lower.trim_end().ends_with('?') && is_explicit_procedural_cue(lower))
}

fn is_standing_rule_cue(lower: &str) -> bool {
    lower.contains("always ")
        || lower.contains("never ")
        || lower.contains("must ")
        || lower.contains("selalu ")
        || lower.contains("jangan pernah ")
        || lower.contains("wajib ")
}

fn is_preference_cue(lower: &str) -> bool {
    lower.contains("prefer ") || lower.contains("lebih suka ") || lower.contains("my favorite ")
}

fn is_semantic_fact_cue(lower: &str) -> bool {
    lower.contains("switched to ")
        || lower.contains("migrated to ")
        || lower.contains("migrated ")
        || lower.contains("decided to ")
        || lower.contains("replaced ")
        || lower.contains("moved to ")
        || lower.contains("pindah ke ")
        || lower.contains("ganti ke ")
        || lower.contains("sekarang pakai ")
}

pub fn classify_text_heuristically(lower: &str, is_verified: bool) -> ItemType {
    if is_verified && is_explicit_procedural_cue(lower) {
        return ItemType::ProceduralSkill;
    }
    if is_standing_rule_cue(lower) {
        return ItemType::StandingRule;
    }
    if is_preference_cue(lower) {
        return ItemType::Preference;
    }
    if is_semantic_fact_cue(lower) {
        return ItemType::SemanticFact;
    }
    ItemType::EpisodicNote
}

fn classify_event_heuristically(event: &MemoryEvent, lower: &str) -> ItemType {
    classify_text_heuristically(lower, event.verification_status.is_verified())
}

fn is_explicit_procedural_cue(lower: &str) -> bool {
    lower.contains("how to ")
        || lower.contains("workaround:")
        || lower.contains("runbook:")
        || lower.contains("recipe:")
        || lower.contains("workflow:")
        || lower.contains("fix:")
        || lower.contains("langkah:")
        || lower.contains("cara ")
}

fn count_meaningful_tokens(lower: &str) -> usize {
    const FILLER: &[&str] = &[
        "ok", "okay", "oke", "okeee", "sip", "siap", "gas", "lanjut", "cocok", "nice", "mantap",
        "keren", "thanks", "thank", "you", "tengkyu", "makasih", "terima", "kasih", "bro", "bre",
        "brok", "guys", "cuk", "cukkkk", "jir", "done", "all", "good", "for", "ur", "help", "ya",
        "yak", "yg", "deh", "dong", "ae", "aja", "ntar", "dulu", "udah", "dah", "ijo", "gausah",
        "gapapa", "btw", "oh", "nah", "yo", "ini", "itu", "di", "ke", "dari", "yang", "dan",
        "atau", "bisa", "ga", "gak", "nggak", "belum", "blm", "kalo", "kalau", "gw", "gua", "aku",
        "lu", "lo", "km", "kita", "nya", "sih", "kan", "nih", "tuh", "kok", "bener", "benerrr",
        "banget", "cuma", "doang", "masih", "lagi", "baru", "tadi", "skrg", "sekarang", "sama",
        "buat", "untuk", "ada", "juga", "tp", "tapi", "soalnya", "kayaknya", "keknya", "the", "a",
        "an", "is", "are", "was", "were", "be", "to", "of", "in", "on", "at", "with", "this",
        "that", "it", "i", "we", "me", "my", "our", "please", "pls", "just", "very", "so", "too",
        "well", "still", "now", "then", "here", "there", "also", "mean", "yes", "no", "yeah",
        "yep", "nope", "enough", "manual",
    ];
    lower
        .split_whitespace()
        .filter(|raw| {
            let cleaned = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-');
            cleaned.len() >= 2
                && !cleaned.chars().all(|c| c.is_ascii_digit())
                && !cleaned.starts_with("wkwk")
                && !cleaned.starts_with("awka")
                && !cleaned.starts_with("haha")
                && !FILLER.contains(&cleaned)
        })
        .count()
}

fn is_pure_question(trimmed: &str, lower: &str) -> bool {
    if has_path_or_url(trimmed) {
        return false;
    }
    let has_question_mark = trimmed.ends_with('?');
    let ends_interrogative = [
        " blm", " belum", " gimana", " ga", " gak", " enggak", " nggak", " kah",
    ]
    .iter()
    .any(|suffix| lower.ends_with(suffix));
    let starts_interrogative = [
        "gimana ",
        "bagaimana ",
        "kenapa ",
        "knp ",
        "apakah ",
        "emang ",
        "mending ",
        "estimasi ",
        "berapa ",
        "brp ",
        "lu inget ",
        "what ",
        "why ",
        "where ",
        "when ",
        "who ",
        "can you ",
        "do we ",
        "is it ",
        "should we ",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix));

    if !has_question_mark && !starts_interrogative && !ends_interrogative {
        return false;
    }
    if let Some((prefix, _)) = trimmed.rsplit_once(['.', '\n']) {
        if prefix.trim().chars().count() >= 25 && !prefix.trim().ends_with('?') {
            return false;
        }
    }
    true
}

fn is_ephemeral_command(lower: &str) -> bool {
    const COMMAND_PHRASES: &[&str] = &[
        "commit dan push",
        "commit push",
        "commit & push",
        "push dulu",
        "udah gw push",
        "dah gw push",
        "dah beres",
        "donlod bro",
        "cek ci",
        "ci merah",
        "benchmarknya merah",
        "merah guys",
        "coba cek ",
        "coba list ",
        "coba commit",
        "jangan run ",
        "jangan test",
        "rapihin sekarang",
        "beresin semua",
        "beresin ae",
        "bump versi",
        "patch versi",
        "update binary",
        "tinggal nunggu",
        "taro ke notes",
        "bantu set",
        "lanjut langsung",
        "pull terbaru",
        "gaperlu cek",
        "gaperlu run",
    ];
    COMMAND_PHRASES.iter().any(|phrase| lower.contains(phrase))
}

fn has_path_or_url(content: &str) -> bool {
    let lower = content.to_lowercase();
    if lower.contains("http://") || lower.contains("https://") || content.contains("~/") {
        return true;
    }
    if content.contains(":\\") {
        return true;
    }
    content.split_whitespace().any(|tok| {
        let cleaned = tok.trim_matches(|c: char| {
            !c.is_alphanumeric() && c != '/' && c != '.' && c != '_' && c != '-'
        });
        if let Some((left, right)) = cleaned.split_once('/') {
            !left.is_empty()
                && !right.is_empty()
                && left.chars().any(char::is_alphanumeric)
                && right.chars().any(char::is_alphanumeric)
                && (right.contains('.') || right.contains('/') || left.contains('.'))
        } else {
            false
        }
    })
}

fn has_date_anchor(content: &str) -> bool {
    content.contains("[ref:")
        || content.as_bytes().windows(10).any(|w| {
            w[0] == b'2'
                && w[1] == b'0'
                && w[2].is_ascii_digit()
                && w[3].is_ascii_digit()
                && w[4] == b'-'
                && w[5].is_ascii_digit()
                && w[6].is_ascii_digit()
                && w[7] == b'-'
                && w[8].is_ascii_digit()
                && w[9].is_ascii_digit()
        })
}

fn has_domain_anchor(lower: &str) -> bool {
    const ANCHORS: &[&str] = &[
        "plan",
        "arsitektur",
        "architecture",
        "schema",
        "database",
        "sqlite",
        "terpusat",
        "centralized",
        "server",
        "lokal",
        "local",
        "refactor",
        "pipeline",
        "config",
        "konfigurasi",
        "interview",
        "readme",
        "license",
        "benchmark",
        "longmemeval",
        "model",
        "embedding",
        "endpoint",
        "deploy",
        "migrasi",
        "migrate",
        "folder",
        "directory",
        "workspace",
        "policy",
        "timeout",
        "backoff",
        "retry",
        "cache",
        "index",
        "vulkan",
        "llama",
        "gemma",
        "rust",
        "python",
        "oauth",
        "token",
        "webhook",
        "multi harness",
        "multi-harness",
    ];
    ANCHORS.iter().any(|kw| lower.contains(kw))
}

fn has_mid_sentence_named_entity(content: &str) -> bool {
    for (idx, raw) in content.split_whitespace().enumerate() {
        let cleaned = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-');
        if cleaned.len() < 2 {
            continue;
        }
        let all_upper_acronym = cleaned.len() >= 2
            && cleaned.len() <= 8
            && cleaned
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            && cleaned.chars().any(|c| c.is_ascii_uppercase())
            && !matches!(cleaned, "OK" | "CI" | "PR");
        if all_upper_acronym {
            return true;
        }
        if idx > 0
            && cleaned.len() >= 4
            && cleaned.chars().next().is_some_and(char::is_uppercase)
            && cleaned.chars().skip(1).any(char::is_lowercase)
        {
            return true;
        }
    }
    false
}

pub fn build_candidate_from_assessment(
    event: &MemoryEvent,
    item_type: ItemType,
    confidence: f64,
) -> ExtractedCandidate {
    let anchored = anchor_relative_dates(&event.content_raw, &event.occurred_at);
    let supersedes_hint = if matches!(
        item_type,
        ItemType::StandingRule | ItemType::Preference | ItemType::SemanticFact
    ) {
        Some(anchored.clone())
    } else {
        None
    };
    let entities = extract_simple_entities(&anchored);
    ExtractedCandidate {
        item_type,
        content: anchored,
        source_event_ids: vec![event.id.clone()],
        valid_from: Some(event.occurred_at.clone()),
        supersedes_hint,
        confidence: confidence.clamp(0.0, 1.0),
        entities,
    }
}

fn extract_simple_entities(content: &str) -> Vec<(String, String)> {
    let mut entities = Vec::new();
    let mut seen = HashSet::new();
    for raw in content.split_whitespace() {
        let cleaned =
            raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_' && c != '/');
        if cleaned.len() >= 3
            && (cleaned.contains('/') || cleaned.chars().next().is_some_and(char::is_uppercase))
            && seen.insert(cleaned.to_string())
        {
            let kind = if cleaned.contains('/') {
                "path"
            } else {
                "entity"
            };
            entities.push((cleaned.to_string(), kind.to_string()));
        }
    }
    entities.truncate(8);
    entities
}
