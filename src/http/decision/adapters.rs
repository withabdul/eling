use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use ureq::Agent;

use crate::core::error::Result;
use crate::http::{build_agent, normalize_base_url};

use super::{
    evaluate_heuristic_fallback, DecisionAnswer, DecisionClient, DecisionQuestion, DecisionRequest,
    DecisionResponse,
};

pub struct GeminiDecisionClient {
    base_url: String,
    model: String,
    api_key: String,
    agent: Agent,
}

impl GeminiDecisionClient {
    pub fn new(base_url: String, model: String, api_key: String, timeout_ms: u64) -> Self {
        Self {
            base_url: normalize_base_url(&base_url),
            model,
            api_key,
            agent: build_agent(timeout_ms, 500),
        }
    }

    fn endpoint(&self) -> String {
        if self.base_url.ends_with("/decisions") {
            self.base_url.clone()
        } else {
            format!("{}/decisions", self.base_url)
        }
    }
}

impl DecisionClient for GeminiDecisionClient {
    fn provider_name(&self) -> &str {
        "gemini"
    }

    fn evaluate(&self, request: &DecisionRequest) -> Result<DecisionResponse> {
        if request.questions.is_empty() {
            return Ok(DecisionResponse {
                provider: self.provider_name().to_string(),
                answers: BTreeMap::new(),
                fallback_used: false,
            });
        }
        let body = json!({
            "model": self.model,
            "input": request.context,
            "questions": encode_criteria_questions(&request.questions),
        });
        let result = self
            .agent
            .post(&self.endpoint())
            .header("x-goog-api-key", &self.api_key)
            .send_json(&body);
        decode_http_decision_result("gemini", result, request)
    }
}

pub struct JevDecisionClient {
    base_url: String,
    model: String,
    api_key: String,
    agent: Agent,
}

impl JevDecisionClient {
    pub fn new(base_url: String, model: String, api_key: String, timeout_ms: u64) -> Self {
        Self {
            base_url: normalize_base_url(&base_url),
            model,
            api_key,
            agent: build_agent(timeout_ms, 500),
        }
    }

    fn endpoint(&self) -> String {
        if self.base_url.ends_with("/decide") || self.base_url.ends_with("/systemone") {
            self.base_url.clone()
        } else {
            format!("{}/decide", self.base_url)
        }
    }
}

impl DecisionClient for JevDecisionClient {
    fn provider_name(&self) -> &str {
        "jev"
    }

    fn evaluate(&self, request: &DecisionRequest) -> Result<DecisionResponse> {
        if request.questions.is_empty() {
            return Ok(DecisionResponse {
                provider: self.provider_name().to_string(),
                answers: BTreeMap::new(),
                fallback_used: false,
            });
        }
        let body = json!({
            "model": self.model,
            "state": request.context,
            "questions": encode_criteria_questions(&request.questions),
        });
        let result = self
            .agent
            .post(&self.endpoint())
            .header("Authorization", format!("Bearer {}", self.api_key))
            .send_json(&body);
        decode_http_decision_result("jev", result, request)
    }
}

pub struct HttpDecisionClient {
    base_url: String,
    model: String,
    api_key: Option<String>,
    agent: Agent,
}

#[derive(Serialize)]
struct GenericDecisionBody<'a> {
    model: &'a str,
    context: &'a str,
    questions: &'a BTreeMap<String, DecisionQuestion>,
}

impl HttpDecisionClient {
    pub fn new(base_url: String, model: String, api_key: Option<String>, timeout_ms: u64) -> Self {
        Self {
            base_url: normalize_base_url(&base_url),
            model,
            api_key: api_key.filter(|k| !k.trim().is_empty()),
            agent: build_agent(timeout_ms, 500),
        }
    }
}

impl DecisionClient for HttpDecisionClient {
    fn provider_name(&self) -> &str {
        "http"
    }

    fn evaluate(&self, request: &DecisionRequest) -> Result<DecisionResponse> {
        if request.questions.is_empty() {
            return Ok(DecisionResponse {
                provider: self.provider_name().to_string(),
                answers: BTreeMap::new(),
                fallback_used: false,
            });
        }
        let body = GenericDecisionBody {
            model: &self.model,
            context: &request.context,
            questions: &request.questions,
        };
        let mut req = self.agent.post(&self.base_url);
        if let Some(ref key) = self.api_key {
            req = req.header("Authorization", format!("Bearer {key}"));
        }
        let result = req.send_json(&body);
        decode_http_decision_result("http", result, request)
    }
}

fn encode_criteria_questions(questions: &BTreeMap<String, DecisionQuestion>) -> Value {
    let mut map = Map::new();
    for (key, question) in questions {
        let encoded = match question {
            DecisionQuestion::Noul { instructions } => json!({
                "type": "noul",
                "instructions": instructions,
            }),
            DecisionQuestion::Choice {
                instructions,
                options,
            } => json!({
                "type": "choice",
                "instructions": instructions,
                "criteria": options,
            }),
            DecisionQuestion::Score {
                instructions,
                levels,
            } => json!({
                "type": "score",
                "instructions": instructions,
                "criteria": levels,
            }),
        };
        map.insert(key.clone(), encoded);
    }
    Value::Object(map)
}

fn decode_http_decision_result(
    provider: &str,
    result: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    request: &DecisionRequest,
) -> Result<DecisionResponse> {
    match result {
        Ok(mut resp) => match resp.body_mut().read_json::<Value>() {
            Ok(payload) => match parse_decision_payload(provider, &payload, request) {
                Some(parsed) => Ok(parsed),
                None => {
                    evaluate_heuristic_fallback(provider, "missing or invalid answers", request)
                }
            },
            Err(err) => {
                evaluate_heuristic_fallback(provider, &format!("response decode: {err}"), request)
            }
        },
        Err(err) => evaluate_heuristic_fallback(provider, &format!("http request: {err}"), request),
    }
}

pub(crate) fn parse_decision_payload(
    provider: &str,
    payload: &Value,
    request: &DecisionRequest,
) -> Option<DecisionResponse> {
    let container = payload
        .get("answers")
        .or_else(|| payload.get("decisions"))
        .and_then(Value::as_object)?;
    let mut answers = BTreeMap::new();
    for (key, question) in &request.questions {
        let Some(raw) = container.get(key) else {
            continue;
        };
        if let Some(parsed) = parse_single_answer(question, raw) {
            answers.insert(key.clone(), parsed);
        }
    }
    if answers.is_empty() && !request.questions.is_empty() {
        return None;
    }
    Some(DecisionResponse {
        provider: provider.to_string(),
        answers,
        fallback_used: false,
    })
}

fn parse_single_answer(question: &DecisionQuestion, raw: &Value) -> Option<DecisionAnswer> {
    let obj = raw.as_object()?;
    match question {
        DecisionQuestion::Noul { .. } => {
            let probability = obj
                .get("noul")
                .or_else(|| obj.get("probability"))
                .and_then(Value::as_f64)
                .or_else(|| {
                    obj.get("value")
                        .and_then(Value::as_bool)
                        .map(|b| if b { 0.90 } else { 0.10 })
                })?
                .clamp(0.0, 1.0);
            let confidence = obj
                .get("confidence")
                .and_then(Value::as_f64)
                .unwrap_or_else(|| ((probability - 0.5).abs() * 2.0).clamp(0.0, 1.0))
                .clamp(0.0, 1.0);
            Some(DecisionAnswer::Noul {
                probability,
                confidence,
            })
        }
        DecisionQuestion::Choice { .. } => {
            let probabilities = parse_probability_map(obj.get("probabilities"));
            let selected = obj
                .get("selectedKey")
                .or_else(|| obj.get("selected_key"))
                .or_else(|| obj.get("selected"))
                .or_else(|| obj.get("value"))
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .or_else(|| {
                    probabilities
                        .iter()
                        .max_by(|a, b| a.1.total_cmp(b.1))
                        .map(|(k, _)| k.clone())
                })?;
            let confidence = obj
                .get("confidence")
                .and_then(Value::as_f64)
                .or_else(|| probabilities.get(&selected).copied())
                .unwrap_or(0.5)
                .clamp(0.0, 1.0);
            Some(DecisionAnswer::Choice {
                selected,
                probabilities,
                confidence,
            })
        }
        DecisionQuestion::Score { .. } => {
            let probabilities = parse_probability_map(obj.get("probabilities"));
            let score = obj
                .get("score")
                .or_else(|| obj.get("value"))
                .and_then(Value::as_f64)?;
            let confidence = obj
                .get("confidence")
                .and_then(Value::as_f64)
                .or_else(|| probabilities.values().copied().reduce(f64::max))
                .unwrap_or(0.5)
                .clamp(0.0, 1.0);
            Some(DecisionAnswer::Score {
                score,
                probabilities,
                confidence,
            })
        }
    }
}

fn parse_probability_map(raw: Option<&Value>) -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    let Some(obj) = raw.and_then(Value::as_object) else {
        return out;
    };
    for (k, v) in obj {
        if let Some(num) = v.as_f64() {
            out.insert(k.clone(), num.clamp(0.0, 1.0));
        }
    }
    out
}
