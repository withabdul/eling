use chrono::Duration;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration as StdDuration;
use ureq::Agent;

use crate::domain::{
    now_iso8601, parse_iso8601, ItemType, MemoryEvent, NewMemoryItem, RelationKind, ScopeUri,
    VerificationStatus,
};
use crate::embedder::Embedder;
use crate::error::{ElingError, Result};
use crate::fast_path::sync_standing_rules_file;
use crate::store::MemoryStore;

const SLEEP_LEASE_KEY: &str = "sleep_consolidator";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractedCandidate {
    pub item_type: ItemType,
    pub content: String,
    pub source_event_ids: Vec<String>,
    pub valid_from: Option<String>,
    pub supersedes_hint: Option<String>,
    pub confidence: f64,
    #[serde(default)]
    pub entities: Vec<(String, String)>,
}

pub trait LlmConsolidationClient: Send + Sync {
    fn extract_items(&self, events: &[MemoryEvent]) -> Result<Vec<ExtractedCandidate>>;
}

#[derive(Debug, Clone)]
pub struct LlmConfig {
    pub provider: String,
    pub model: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub timeout_ms: u64,
}

impl LlmConfig {
    pub fn from_env() -> Self {
        let provider = std::env::var("ELING_LLM_PROVIDER")
            .unwrap_or_else(|_| "heuristic".to_string())
            .to_lowercase();
        let default_model = match provider.as_str() {
            "gemini" => "gemini-2.5-flash-lite".to_string(),
            _ => "gpt-4o-mini".to_string(),
        };
        let model = std::env::var("ELING_LLM_MODEL").unwrap_or(default_model);
        let default_url = match provider.as_str() {
            "gemini" => "https://generativelanguage.googleapis.com/v1beta".to_string(),
            _ => "https://api.openai.com/v1".to_string(),
        };
        let base_url = std::env::var("ELING_LLM_URL").unwrap_or(default_url);
        let api_key = std::env::var("ELING_LLM_API_KEY")
            .ok()
            .or_else(|| std::env::var("GEMINI_API_KEY").ok())
            .or_else(|| std::env::var("OPENAI_API_KEY").ok());
        let timeout_ms = std::env::var("ELING_LLM_TIMEOUT_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(20_000);
        Self {
            provider,
            model,
            base_url,
            api_key,
            timeout_ms,
        }
    }

    pub fn build(&self) -> Box<dyn LlmConsolidationClient> {
        match (self.provider.as_str(), self.api_key.clone()) {
            ("openai" | "openai-compatible", Some(key)) if !key.trim().is_empty() => {
                Box::new(OpenAiCompatibleLlm::new(
                    self.base_url.clone(),
                    self.model.clone(),
                    key,
                    self.timeout_ms,
                ))
            }
            ("gemini", Some(key)) if !key.trim().is_empty() => Box::new(GeminiLlm::new(
                self.base_url.clone(),
                self.model.clone(),
                key,
                self.timeout_ms,
            )),
            _ => Box::new(HeuristicConsolidator),
        }
    }
}

pub struct HeuristicConsolidator;

impl LlmConsolidationClient for HeuristicConsolidator {
    fn extract_items(&self, events: &[MemoryEvent]) -> Result<Vec<ExtractedCandidate>> {
        let mut items = Vec::new();
        for event in events {
            if !passes_admission_gate(&event.content_raw) {
                continue;
            }
            let anchored = anchor_relative_dates(&event.content_raw, &event.occurred_at);
            let lower = anchored.to_lowercase();
            let item_type = classify_event_heuristically(event, &lower);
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

pub struct OpenAiCompatibleLlm {
    base_url: String,
    model: String,
    api_key: String,
    agent: Agent,
}

#[derive(Serialize)]
struct OpenAiChatRequest<'a> {
    model: &'a str,
    temperature: f32,
    messages: Vec<OpenAiMessage>,
}

#[derive(Serialize)]
struct OpenAiMessage {
    role: &'static str,
    content: String,
}

#[derive(Deserialize)]
struct OpenAiChatResponse {
    choices: Vec<OpenAiChoice>,
}

#[derive(Deserialize)]
struct OpenAiChoice {
    message: OpenAiChoiceMessage,
}

#[derive(Deserialize)]
struct OpenAiChoiceMessage {
    content: String,
}

impl OpenAiCompatibleLlm {
    pub fn new(base_url: String, model: String, api_key: String, timeout_ms: u64) -> Self {
        let config = Agent::config_builder()
            .timeout_global(Some(StdDuration::from_millis(timeout_ms.max(1000))))
            .build();
        let agent = Agent::new_with_config(config);
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            model,
            api_key,
            agent,
        }
    }
}

impl LlmConsolidationClient for OpenAiCompatibleLlm {
    fn extract_items(&self, events: &[MemoryEvent]) -> Result<Vec<ExtractedCandidate>> {
        if events.is_empty() {
            return Ok(Vec::new());
        }
        let prompt = build_consolidation_prompt(events);
        let url = format!("{}/chat/completions", self.base_url);
        let req_body = OpenAiChatRequest {
            model: &self.model,
            temperature: 0.0,
            messages: vec![
                OpenAiMessage {
                    role: "system",
                    content: CONSOLIDATION_SYSTEM_PROMPT.to_string(),
                },
                OpenAiMessage {
                    role: "user",
                    content: prompt,
                },
            ],
        };
        let result = self
            .agent
            .post(&url)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .send_json(&req_body);
        match result {
            Ok(mut resp) => {
                let parsed: OpenAiChatResponse = resp
                    .body_mut()
                    .read_json()
                    .map_err(|e| ElingError::Consolidation(e.to_string()))?;
                let raw_text = parsed
                    .choices
                    .into_iter()
                    .next()
                    .map(|c| c.message.content)
                    .unwrap_or_default();
                parse_llm_candidates(&raw_text)
                    .or_else(|_| HeuristicConsolidator.extract_items(events))
            }
            Err(_) => HeuristicConsolidator.extract_items(events),
        }
    }
}

pub struct GeminiLlm {
    base_url: String,
    model: String,
    api_key: String,
    agent: Agent,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiRequest {
    contents: Vec<GeminiContent>,
    generation_config: GeminiGenerationConfig,
}

#[derive(Serialize)]
struct GeminiContent {
    role: &'static str,
    parts: Vec<GeminiPart>,
}

#[derive(Serialize)]
struct GeminiPart {
    text: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiGenerationConfig {
    temperature: f32,
    response_mime_type: &'static str,
}

#[derive(Deserialize)]
struct GeminiResponse {
    candidates: Vec<GeminiCandidate>,
}

#[derive(Deserialize)]
struct GeminiCandidate {
    content: GeminiRespContent,
}

#[derive(Deserialize)]
struct GeminiRespContent {
    parts: Vec<GeminiRespPart>,
}

#[derive(Deserialize)]
struct GeminiRespPart {
    text: String,
}

impl GeminiLlm {
    pub fn new(base_url: String, model: String, api_key: String, timeout_ms: u64) -> Self {
        let config = Agent::config_builder()
            .timeout_global(Some(StdDuration::from_millis(timeout_ms.max(1000))))
            .build();
        let agent = Agent::new_with_config(config);
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            model,
            api_key,
            agent,
        }
    }
}

impl LlmConsolidationClient for GeminiLlm {
    fn extract_items(&self, events: &[MemoryEvent]) -> Result<Vec<ExtractedCandidate>> {
        if events.is_empty() {
            return Ok(Vec::new());
        }
        let prompt = format!(
            "{}\n\n{}",
            CONSOLIDATION_SYSTEM_PROMPT,
            build_consolidation_prompt(events)
        );
        let url = format!(
            "{}/models/{}:generateContent?key={}",
            self.base_url, self.model, self.api_key
        );
        let body = GeminiRequest {
            contents: vec![GeminiContent {
                role: "user",
                parts: vec![GeminiPart { text: prompt }],
            }],
            generation_config: GeminiGenerationConfig {
                temperature: 0.0,
                response_mime_type: "application/json",
            },
        };
        match self.agent.post(&url).send_json(&body) {
            Ok(mut resp) => {
                let parsed: GeminiResponse = resp
                    .body_mut()
                    .read_json()
                    .map_err(|e| ElingError::Consolidation(e.to_string()))?;
                let text = parsed
                    .candidates
                    .into_iter()
                    .next()
                    .and_then(|c| c.content.parts.into_iter().next())
                    .map(|p| p.text)
                    .unwrap_or_default();
                parse_llm_candidates(&text)
                    .or_else(|_| HeuristicConsolidator.extract_items(events))
            }
            Err(_) => HeuristicConsolidator.extract_items(events),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ConsolidatorConfig {
    pub batch_limit: usize,
    pub embed_batch_limit: usize,
    pub lease_ttl_secs: i64,
    pub rules_md_path: Option<PathBuf>,
    pub default_scope: ScopeUri,
}

impl ConsolidatorConfig {
    pub fn new(default_scope: ScopeUri, rules_md_path: Option<PathBuf>) -> Self {
        Self {
            batch_limit: 100,
            embed_batch_limit: 128,
            lease_ttl_secs: 180,
            rules_md_path,
            default_scope,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SleepReport {
    pub acquired_lease: bool,
    pub events_processed: usize,
    pub items_created: usize,
    pub items_superseded: usize,
    pub descendants_repaired: usize,
    pub vectors_backfilled: usize,
    pub rules_synced: bool,
}

pub struct SleepConsolidator<'a> {
    store: &'a MemoryStore,
    llm: &'a dyn LlmConsolidationClient,
    embedder: &'a dyn Embedder,
    config: ConsolidatorConfig,
}

impl<'a> SleepConsolidator<'a> {
    pub fn new(
        store: &'a MemoryStore,
        llm: &'a dyn LlmConsolidationClient,
        embedder: &'a dyn Embedder,
        config: ConsolidatorConfig,
    ) -> Self {
        Self {
            store,
            llm,
            embedder,
            config,
        }
    }

    pub fn run_once<F>(&self, owner_pid: u32, is_pid_alive: F) -> Result<SleepReport>
    where
        F: Fn(u32) -> bool,
    {
        let acquired = self.store.try_acquire_lease(
            SLEEP_LEASE_KEY,
            owner_pid,
            self.config.lease_ttl_secs,
            is_pid_alive,
        )?;
        if !acquired {
            return Ok(SleepReport {
                acquired_lease: false,
                ..SleepReport::default()
            });
        }

        let outcome = self.execute_cycle();
        let _ = self.store.release_lease(SLEEP_LEASE_KEY, owner_pid);
        outcome
    }

    fn execute_cycle(&self) -> Result<SleepReport> {
        let mut report = SleepReport {
            acquired_lease: true,
            ..SleepReport::default()
        };

        let events = self.store.list_unconsolidated_events(self.config.batch_limit)?;
        if !events.is_empty() {
            let event_map: HashMap<String, &MemoryEvent> =
                events.iter().map(|e| (e.id.clone(), e)).collect();
            let admitted: Vec<MemoryEvent> = events
                .iter()
                .filter(|e| passes_admission_gate(&e.content_raw))
                .cloned()
                .collect();

            let extracted = if admitted.is_empty() {
                Vec::new()
            } else {
                self.llm.extract_items(&admitted)?
            };

            for candidate in extracted {
                let primary_event = candidate
                    .source_event_ids
                    .iter()
                    .find_map(|id| event_map.get(id).copied())
                    .or_else(|| admitted.first());
                let scope_uri = primary_event
                    .map(|e| e.scope_uri.clone())
                    .unwrap_or_else(|| self.config.default_scope.clone());

                let verification = resolve_verification(&candidate.source_event_ids, &event_map);
                let item_type = if candidate.item_type == ItemType::ProceduralSkill
                    && !verification.is_verified()
                {
                    ItemType::EpisodicNote
                } else {
                    candidate.item_type
                };

                if is_exact_active_duplicate(self.store, &scope_uri, item_type, &candidate.content)? {
                    continue;
                }

                let supersedes_id = match candidate.supersedes_hint {
                    Some(ref hint) => {
                        find_topic_supersede(self.store, &scope_uri, item_type, hint)?
                    }
                    None => None,
                };

                let old_sources: Vec<String> = match supersedes_id {
                    Some(ref old_id) => self
                        .store
                        .get_item(old_id)?
                        .map(|i| i.source_event_ids)
                        .unwrap_or_default(),
                    None => Vec::new(),
                };

                let inserted = self.store.insert_item(NewMemoryItem {
                    item_type,
                    scope_uri: scope_uri.clone(),
                    content: candidate.content,
                    source_event_ids: candidate.source_event_ids,
                    valid_from: candidate
                        .valid_from
                        .or_else(|| primary_event.map(|e| e.occurred_at.clone())),
                    valid_to: None,
                    supersedes_id: supersedes_id.clone(),
                    confidence: candidate.confidence.clamp(0.0, 1.0),
                    verification_status: verification,
                })?;
                report.items_created += 1;

                if supersedes_id.is_some() {
                    report.items_superseded += 1;
                    for old_event_id in old_sources {
                        report.descendants_repaired +=
                            self.store.repair_stale_descendants(&old_event_id)?;
                    }
                }

                for (ent_name, ent_type) in candidate.entities {
                    if let Ok(entity) = self.store.upsert_entity(&ent_name, &ent_type, &scope_uri) {
                        let _ = self.store.add_link(
                            &inserted.id,
                            &entity.id,
                            RelationKind::Mentions,
                            &scope_uri,
                        );
                    }
                }
            }

            let all_ids: Vec<String> = events.iter().map(|e| e.id.clone()).collect();
            self.store
                .mark_events_consolidated(&all_ids, &now_iso8601())?;
            report.events_processed = events.len();
        }

        let unembedded = self
            .store
            .list_unembedded_records(self.config.embed_batch_limit)?;
        if !unembedded.is_empty() {
            let texts: Vec<String> = unembedded.iter().map(|(_, _, _, t)| t.clone()).collect();
            let vectors = self.embedder.embed_documents(&texts)?;
            for ((record_id, kind, scope, _), maybe_vec) in unembedded.into_iter().zip(vectors) {
                if let Some(vec) = maybe_vec {
                    if self
                        .store
                        .upsert_vector(&record_id, kind, &scope, self.embedder.model_name(), &vec)
                        .is_ok()
                    {
                        report.vectors_backfilled += 1;
                    }
                }
            }
        }

        if let Some(ref rules_path) = self.config.rules_md_path {
            let wildcard_scope = ScopeUri::parse("user:me/proj:*")
                .unwrap_or_else(|_| self.config.default_scope.clone());
            sync_standing_rules_file(self.store, &wildcard_scope, rules_path)?;
            report.rules_synced = true;
        }

        Ok(report)
    }
}

pub fn passes_admission_gate(content: &str) -> bool {
    let trimmed = content.trim();
    if trimmed.len() < 12 {
        return false;
    }
    let lower = trimmed.to_lowercase();
    const TRIVIAL: &[&str] = &[
        "ok",
        "okay",
        "thanks",
        "thank you",
        "got it",
        "sounds good",
        "sure",
        "makasih",
        "terima kasih",
        "siap",
        "oke",
        "mantap",
        "lanjut",
    ];
    if TRIVIAL.contains(&lower.as_str()) {
        return false;
    }
    trimmed.split_whitespace().count() >= 3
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

fn classify_event_heuristically(event: &MemoryEvent, lower: &str) -> ItemType {
    if event.verification_status == VerificationStatus::ToolVerified {
        return ItemType::ProceduralSkill;
    }
    if lower.contains("always ")
        || lower.contains("never ")
        || lower.contains("must ")
        || lower.contains("selalu ")
        || lower.contains("jangan pernah ")
        || lower.contains("wajib ")
    {
        return ItemType::StandingRule;
    }
    if lower.contains("prefer ")
        || lower.contains("lebih suka ")
        || lower.contains("my favorite ")
    {
        return ItemType::Preference;
    }
    if lower.contains("switched to ")
        || lower.contains("migrated to ")
        || lower.contains("decided to ")
        || lower.contains("replaced ")
        || lower.contains("moved to ")
        || lower.contains("pindah ke ")
        || lower.contains("ganti ke ")
        || lower.contains("sekarang pakai ")
    {
        return ItemType::SemanticFact;
    }
    ItemType::EpisodicNote
}

fn resolve_verification(
    source_ids: &[String],
    event_map: &HashMap<String, &MemoryEvent>,
) -> VerificationStatus {
    let mut best = VerificationStatus::Unverified;
    for id in source_ids {
        if let Some(evt) = event_map.get(id) {
            match evt.verification_status {
                VerificationStatus::UserConfirmed => return VerificationStatus::UserConfirmed,
                VerificationStatus::ToolVerified => best = VerificationStatus::ToolVerified,
                VerificationStatus::Unverified => {}
            }
        }
    }
    best
}

fn is_exact_active_duplicate(
    store: &MemoryStore,
    scope_uri: &ScopeUri,
    item_type: ItemType,
    content: &str,
) -> Result<bool> {
    let target = content.trim().to_lowercase();
    let existing = store.list_active_items_by_type(scope_uri, item_type, 100)?;
    Ok(existing
        .iter()
        .any(|i| i.content.trim().to_lowercase() == target))
}

fn find_topic_supersede(
    store: &MemoryStore,
    scope_uri: &ScopeUri,
    item_type: ItemType,
    new_content: &str,
) -> Result<Option<String>> {
    let existing = store.list_active_items_by_type(scope_uri, item_type, 80)?;
    let new_tokens = topic_tokens(new_content);
    if new_tokens.len() < 2 {
        return Ok(None);
    }
    let mut best: Option<(String, f64)> = None;
    for item in existing {
        let old_tokens = topic_tokens(&item.content);
        if old_tokens.is_empty() {
            continue;
        }
        let inter = new_tokens.intersection(&old_tokens).count();
        let union = new_tokens.union(&old_tokens).count();
        let jaccard = (inter as f64) / (union as f64);
        if jaccard >= 0.45 && best.as_ref().is_none_or(|(_, s)| jaccard > *s) {
            best = Some((item.id, jaccard));
        }
    }
    Ok(best.map(|(id, _)| id))
}

fn topic_tokens(text: &str) -> HashSet<String> {
    const STOP: &[&str] = &[
        "the", "and", "for", "with", "that", "this", "from", "into", "switched", "migrated",
        "decided", "always", "never", "prefer", "using", "selalu", "jangan", "pakai", "pindah",
        "ganti", "untuk", "yang", "sekarang",
    ];
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
        .map(|t| t.to_lowercase())
        .filter(|t| t.len() >= 3 && !STOP.contains(&t.as_str()))
        .collect()
}

fn extract_simple_entities(content: &str) -> Vec<(String, String)> {
    let mut entities = Vec::new();
    let mut seen = HashSet::new();
    for raw in content.split_whitespace() {
        let cleaned = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_' && c != '/');
        if cleaned.len() >= 3
            && (cleaned.contains('/') || cleaned.chars().next().is_some_and(|c| c.is_uppercase()))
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

const CONSOLIDATION_SYSTEM_PROMPT: &str = "\
You are Eling's off-path memory consolidator. Convert raw conversation events into a JSON array of memory items.
Each object must contain:
- item_type: one of \"standing_rule\", \"preference\", \"episodic_note\", \"semantic_fact\", \"procedural_skill\"
- content: concise standalone statement with relative dates converted to ISO-8601 dates
- source_event_ids: array of exact event id strings supporting this item
- valid_from: ISO-8601 timestamp from the source event
- supersedes_hint: optional string describing the older fact/rule this replaces, or null
- confidence: number between 0.0 and 1.0
- entities: array of [name, type] pairs
Return ONLY a valid JSON array. Ignore chitchat. Only emit procedural_skill for tool_verified or user_confirmed events.";

fn build_consolidation_prompt(events: &[MemoryEvent]) -> String {
    let mut out = String::from("Events:\n");
    for e in events {
        out.push_str(&format!(
            "- id={} | time={} | author={} | verification={} | text={}\n",
            e.id,
            e.occurred_at,
            e.author_id,
            e.verification_status.as_str(),
            e.content_raw.replace('\n', " ")
        ));
    }
    out
}

fn parse_llm_candidates(raw: &str) -> Result<Vec<ExtractedCandidate>> {
    let trimmed = raw.trim();
    let json_slice = match (trimmed.find('['), trimmed.rfind(']')) {
        (Some(start), Some(end)) if start <= end => &trimmed[start..=end],
        _ => trimmed,
    };
    serde_json::from_str::<Vec<ExtractedCandidate>>(json_slice)
        .map_err(|e| ElingError::Consolidation(e.to_string()))
}
