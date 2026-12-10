use serde_json::json;
use std::collections::BTreeMap;

use crate::core::error::Result;
use crate::http::test_support::spawn_mock_http_server;

use super::super::{
    DecisionClient, DecisionConfig, DecisionRequest, GeminiDecisionClient, HttpDecisionClient,
    JevDecisionClient,
};

#[test]
fn decision_config_defaults_and_fail_open_missing_credentials() {
    let cfg = DecisionConfig {
        provider: "gemini".to_string(),
        model: "gemini-decision-1".to_string(),
        base_url: "https://generativelanguage.googleapis.com/v1beta".to_string(),
        api_key: None,
        timeout_ms: 5_000,
        pre_invocation_filter: false,
    };
    let client = cfg.build();
    assert!(client.is_heuristic());
    assert_eq!(client.provider_name(), "heuristic");

    let http_missing_url = DecisionConfig {
        provider: "http".to_string(),
        model: "default".to_string(),
        base_url: String::new(),
        api_key: None,
        timeout_ms: 5_000,
        pre_invocation_filter: false,
    };
    assert!(http_missing_url.build().is_heuristic());
}

#[test]
fn gemini_decision_adapter_sends_v1beta_schema_and_parses_all_primitives() -> Result<()> {
    let reply = json!({
        "answers": {
            "admit": { "noul": 0.94, "confidence": 0.96 },
            "item_type": {
                "selectedKey": "semantic_fact",
                "probabilities": { "semantic_fact": 0.91, "drop": 0.09 },
                "confidence": 0.91
            },
            "salience": {
                "score": 2.8,
                "probabilities": { "2": 0.2, "3": 0.8 },
                "confidence": 0.85
            }
        }
    });
    let (base_url, handle) = spawn_mock_http_server("200 OK", reply.to_string());
    let client = GeminiDecisionClient::new(
        base_url,
        "gemini-decision-1".to_string(),
        "test-gemini-key".to_string(),
        5_000,
    );

    let mut options = BTreeMap::new();
    options.insert("semantic_fact".to_string(), "Durable fact".to_string());
    options.insert("drop".to_string(), "Ignore".to_string());

    let req = DecisionRequest::new("We migrated storage to SQLite WAL")
        .with_noul("admit", "Should admit?")
        .with_choice("item_type", "Classify", options)
        .with_score(
            "salience",
            "Rate salience",
            vec![
                "noise".to_string(),
                "low".to_string(),
                "mid".to_string(),
                "high".to_string(),
            ],
        );
    let resp = client.evaluate(&req)?;
    let raw_req = handle.join().expect("mock server thread");

    assert!(raw_req.starts_with("POST /decisions HTTP/1.1"));
    assert!(raw_req
        .to_lowercase()
        .contains("x-goog-api-key: test-gemini-key"));
    let body_str = raw_req
        .split_once("\r\n\r\n")
        .map(|(_, b)| b)
        .expect("request body present");
    let body_json: serde_json::Value = serde_json::from_str(body_str)?;
    assert_eq!(body_json["model"], "gemini-decision-1");
    assert_eq!(body_json["input"], "We migrated storage to SQLite WAL");
    assert!(body_json["questions"]["item_type"]["criteria"].is_object());
    assert!(body_json["questions"]["salience"]["criteria"].is_array());
    assert!(!resp.fallback_used);
    assert_eq!(
        resp.get("admit").and_then(|a| a.as_noul()),
        Some((0.94, 0.96))
    );
    assert_eq!(
        resp.get("item_type").and_then(|a| a.as_choice()),
        Some(("semantic_fact", 0.91))
    );
    assert_eq!(
        resp.get("salience").and_then(|a| a.as_score()),
        Some((2.8, 0.85))
    );
    Ok(())
}

#[test]
fn jev_decision_adapter_sends_bearer_state_schema_and_decodes_decisions() -> Result<()> {
    let reply = json!({
        "decisions": {
            "admit": { "type": "noul", "value": true, "probability": 0.89, "confidence": 0.88 },
            "item_type": {
                "type": "choice",
                "value": "standing_rule",
                "probabilities": { "standing_rule": 0.92, "drop": 0.08 },
                "confidence": 0.92
            }
        }
    });
    let (base_url, handle) = spawn_mock_http_server("200 OK", reply.to_string());
    let client = JevDecisionClient::new(
        base_url,
        "jev-latest".to_string(),
        "test-jev-token".to_string(),
        5_000,
    );

    let mut options = BTreeMap::new();
    options.insert("standing_rule".to_string(), "Rule".to_string());
    options.insert("drop".to_string(), "Drop".to_string());
    let req = DecisionRequest::new("Always use bun instead of npm")
        .with_noul("admit", "Admit?")
        .with_choice("item_type", "Type?", options);

    let resp = client.evaluate(&req)?;
    let raw_req = handle.join().expect("mock server thread");

    assert!(raw_req.starts_with("POST /decide HTTP/1.1"));
    assert!(raw_req
        .to_lowercase()
        .contains("authorization: bearer test-jev-token"));
    let body_str = raw_req
        .split_once("\r\n\r\n")
        .map(|(_, b)| b)
        .expect("request body present");
    let body_json: serde_json::Value = serde_json::from_str(body_str)?;
    assert_eq!(body_json["model"], "jev-latest");
    assert_eq!(body_json["state"], "Always use bun instead of npm");
    assert!(!resp.fallback_used);
    assert_eq!(
        resp.get("item_type").and_then(|a| a.as_choice()),
        Some(("standing_rule", 0.92))
    );
    Ok(())
}

#[test]
fn generic_http_adapter_decodes_answers_and_fails_open_on_server_error() -> Result<()> {
    let reply = json!({
        "answers": {
            "admit": { "probability": 0.82, "confidence": 0.80 }
        }
    });
    let (url, handle) = spawn_mock_http_server("200 OK", reply.to_string());
    let client = HttpDecisionClient::new(url, "local-sys1".to_string(), None, 5_000);
    let req =
        DecisionRequest::new("We switched CI to sharded runners").with_noul("admit", "Admit?");
    let resp = client.evaluate(&req)?;
    let raw_req = handle.join().expect("mock server thread");
    let body_str = raw_req
        .split_once("\r\n\r\n")
        .map(|(_, b)| b)
        .expect("request body present");
    let body_json: serde_json::Value = serde_json::from_str(body_str)?;
    assert_eq!(body_json["model"], "local-sys1");
    assert_eq!(body_json["context"], "We switched CI to sharded runners");
    assert!(!resp.fallback_used);
    assert_eq!(
        resp.get("admit").and_then(|a| a.as_noul()),
        Some((0.82, 0.80))
    );

    let (err_url, err_handle) =
        spawn_mock_http_server("500 Internal Server Error", "{}".to_string());
    let err_client = HttpDecisionClient::new(err_url, "local-sys1".to_string(), None, 5_000);
    let fallback_resp = err_client.evaluate(&req)?;
    let _ = err_handle.join();
    assert!(fallback_resp.fallback_used);
    assert_eq!(fallback_resp.provider, "heuristic");
    Ok(())
}
