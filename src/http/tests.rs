use crate::core::config::EmbedFileConfig;
use crate::core::domain::{ActorRole, ItemType, MemoryEvent, ScopeUri, VerificationStatus};
use crate::core::error::Result;

use super::embedder::{
    resolve_sleep_embed_timeout_ms, Embedder, EmbedderConfig, OllamaEmbedder, OpenAiEmbedder,
};
use super::llm::{GeminiLlm, LlmConsolidationClient, OpenAiCompatibleLlm};
use super::test_support::spawn_mock_http_server;

#[test]
fn ollama_embedder_formats_gemma_prefix_and_truncates_dims() -> Result<()> {
    let (base_url, handle) =
        spawn_mock_http_server("200 OK", r#"{"embeddings":[[3.0,4.0,99.0]]}"#.to_string());
    let embedder = OllamaEmbedder::new(
        base_url,
        "embeddinggemma-2".to_string(),
        Some(2),
        2_000,
        false,
    );

    let vector = embedder
        .embed_query("sqlite wal")?
        .expect("embedding returned");
    assert_eq!(vector.len(), 2);
    assert!((vector[0] - 0.6).abs() < 1e-5);
    assert!((vector[1] - 0.8).abs() < 1e-5);

    let raw_req = handle.join().expect("server thread joined");
    assert!(raw_req.contains("POST /api/embed"));
    assert!(raw_req.contains("task: search result | query: sqlite wal"));
    Ok(())
}

#[test]
fn openai_embedder_sends_bearer_token_and_pads_missing_vectors() -> Result<()> {
    let (base_url, handle) = spawn_mock_http_server(
        "200 OK",
        r#"{"data":[{"embedding":[0.0,5.0]}]}"#.to_string(),
    );
    let embedder = OpenAiEmbedder::new(
        base_url,
        "text-embedding-3-small".to_string(),
        Some("secret-key".to_string()),
        None,
        2_000,
        false,
    );

    let docs = vec!["doc one".to_string(), "doc two".to_string()];
    let vectors = embedder.embed_documents(&docs)?;
    assert_eq!(vectors.len(), 2);
    assert!(vectors[0].is_some());
    assert!(vectors[1].is_none());

    let raw_req = handle.join().expect("server thread joined");
    assert!(raw_req.contains("POST /embeddings"));
    assert!(
        raw_req.contains("Authorization: Bearer secret-key")
            || raw_req.contains("authorization: Bearer secret-key")
    );
    Ok(())
}

#[test]
fn embedder_respects_fail_open_and_fail_closed() -> Result<()> {
    let (base_url_open, h_open) = spawn_mock_http_server(
        "500 Internal Server Error",
        r#"{"error":"boom"}"#.to_string(),
    );
    let fail_open = OllamaEmbedder::new(
        base_url_open,
        "embeddinggemma-2".to_string(),
        None,
        1_000,
        true,
    );
    assert!(fail_open.embed_query("hello")?.is_none());
    let _ = h_open.join();

    let (base_url_closed, h_closed) = spawn_mock_http_server(
        "500 Internal Server Error",
        r#"{"error":"boom"}"#.to_string(),
    );
    let fail_closed = OllamaEmbedder::new(
        base_url_closed,
        "embeddinggemma-2".to_string(),
        None,
        1_000,
        false,
    );
    assert!(fail_closed.embed_query("hello").is_err());
    let _ = h_closed.join();
    Ok(())
}

fn sample_event() -> MemoryEvent {
    MemoryEvent {
        id: "evt_1".to_string(),
        seq_no: 1,
        session_id: "s1".to_string(),
        scope_uri: ScopeUri::default_personal("eling"),
        author_id: "user".to_string(),
        actor_role: ActorRole::User,
        content_raw: "We switched to Rust for the local SQLite memory engine".to_string(),
        occurred_at: "2026-12-06T08:00:00Z".to_string(),
        ingested_at: "2026-12-06T08:00:00Z".to_string(),
        sha256: "abc".to_string(),
        verification_status: VerificationStatus::UserConfirmed,
        consolidated_at: None,
        token_estimate: 14,
    }
}

#[test]
fn openai_llm_parses_structured_candidates() -> Result<()> {
    let candidate_json = r#"[{"item_type":"semantic_fact","content":"Uses Rust SQLite engine","source_event_ids":["evt_1"],"valid_from":"2026-12-06T08:00:00Z","supersedes_hint":null,"confidence":0.95,"entities":[["Rust","entity"]]}]"#;
    let body = serde_json::json!({
        "choices": [{ "message": { "content": candidate_json } }]
    })
    .to_string();
    let (base_url, handle) = spawn_mock_http_server("200 OK", body);

    let llm = OpenAiCompatibleLlm::new(
        base_url,
        "gpt-4o-mini".to_string(),
        "test-key".to_string(),
        2_000,
    );
    let items = llm.extract_items(&[sample_event()])?;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].content, "Uses Rust SQLite engine");
    assert_eq!(items[0].item_type, ItemType::SemanticFact);

    let raw_req = handle.join().expect("server thread joined");
    assert!(raw_req.contains("POST /chat/completions"));
    Ok(())
}

#[test]
fn gemini_llm_parses_structured_candidates() -> Result<()> {
    let candidate_json = r#"[{"item_type":"standing_rule","content":"Always run clippy","source_event_ids":["evt_1"],"valid_from":"2026-12-06T08:00:00Z","supersedes_hint":null,"confidence":0.9,"entities":[]}]"#;
    let body = serde_json::json!({
        "candidates": [{ "content": { "parts": [{ "text": candidate_json }] } }]
    })
    .to_string();
    let (base_url, handle) = spawn_mock_http_server("200 OK", body);

    let llm = GeminiLlm::new(
        base_url,
        "gemini-2.5-flash-lite".to_string(),
        "gem-key".to_string(),
        2_000,
    );
    let items = llm.extract_items(&[sample_event()])?;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].item_type, ItemType::StandingRule);

    let raw_req = handle.join().expect("server thread joined");
    assert!(raw_req.contains("/models/gemini-2.5-flash-lite:generateContent?key=gem-key"));
    Ok(())
}

#[test]
fn llm_falls_back_to_heuristic_on_http_error() -> Result<()> {
    let (base_url, handle) =
        spawn_mock_http_server("503 Service Unavailable", r#"{"error":"busy"}"#.to_string());
    let llm = OpenAiCompatibleLlm::new(
        base_url,
        "gpt-4o-mini".to_string(),
        "test-key".to_string(),
        2_000,
    );
    let items = llm.extract_items(&[sample_event()])?;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].item_type, ItemType::SemanticFact);
    let _ = handle.join();
    Ok(())
}

#[test]
fn sleep_embed_timeout_uses_batch_floor_and_respects_override() {
    assert_eq!(resolve_sleep_embed_timeout_ms(150, None), 15_000);
    assert_eq!(resolve_sleep_embed_timeout_ms(1_500, None), 15_000);
    assert_eq!(resolve_sleep_embed_timeout_ms(60_000, None), 60_000);
    assert_eq!(resolve_sleep_embed_timeout_ms(1_500, Some(30_000)), 30_000);
    assert_eq!(resolve_sleep_embed_timeout_ms(60_000, Some(5_000)), 5_000);
}

#[test]
fn embedder_fail_open_handles_http_200_non_json_and_openai_sorts_by_index() -> Result<()> {
    let (ollama_url, h_ollama) =
        spawn_mock_http_server("200 OK", "<html>captive portal</html>".to_string());
    let ollama = OllamaEmbedder::new(
        ollama_url,
        "embeddinggemma-2".to_string(),
        None,
        1_000,
        true,
    );
    assert!(ollama.embed_query("hello")?.is_none());
    let _ = h_ollama.join();

    let (openai_bad_url, h_openai_bad) =
        spawn_mock_http_server("200 OK", "<html>proxy error</html>".to_string());
    let openai_open = OpenAiEmbedder::new(
        openai_bad_url,
        "text-embedding-3-small".to_string(),
        None,
        None,
        1_000,
        true,
    );
    assert!(openai_open.embed_query("hello")?.is_none());
    let _ = h_openai_bad.join();

    let (openai_idx_url, h_openai_idx) = spawn_mock_http_server(
        "200 OK",
        r#"{"data":[{"index":1,"embedding":[0.0,1.0]},{"index":0,"embedding":[1.0,0.0]}]}"#
            .to_string(),
    );
    let openai = OpenAiEmbedder::new(
        openai_idx_url,
        "text-embedding-3-small".to_string(),
        None,
        None,
        1_000,
        false,
    );
    let docs = vec!["first".to_string(), "second".to_string()];
    let vectors = openai.embed_documents(&docs)?;
    assert_eq!(vectors[0].as_deref(), Some([1.0_f32, 0.0_f32].as_slice()));
    assert_eq!(vectors[1].as_deref(), Some([0.0_f32, 1.0_f32].as_slice()));
    let _ = h_openai_idx.join();
    Ok(())
}

#[test]
fn embedder_config_resolves_file_fallback_and_env_overrides() {
    let file_cfg = EmbedFileConfig {
        provider: Some("ollama".to_string()),
        url: Some("http://127.0.0.1:11434".to_string()),
        model: Some("embeddinggemma-2".to_string()),
        api_key: None,
        dims: Some(512),
        timeout_ms: Some(250),
        sleep_timeout_ms: None,
        hf_model: None,
    };

    let from_file = EmbedderConfig::resolve_from_sources(
        Some(&file_cfg),
        None,
        None,
        None,
        None,
        None,
        None,
        true,
    );
    assert_eq!(from_file.provider, "ollama");
    assert_eq!(from_file.base_url, "http://127.0.0.1:11434");
    assert_eq!(from_file.target_dims, Some(512));
    assert_eq!(from_file.timeout_ms, 250);

    let field_override = EmbedderConfig::resolve_from_sources(
        Some(&file_cfg),
        None,
        Some("nomic-embed-text".to_string()),
        None,
        None,
        Some(256),
        None,
        true,
    );
    assert_eq!(field_override.provider, "ollama");
    assert_eq!(field_override.model, "nomic-embed-text");
    assert_eq!(field_override.base_url, "http://127.0.0.1:11434");
    assert_eq!(field_override.target_dims, Some(256));

    let provider_override = EmbedderConfig::resolve_from_sources(
        Some(&file_cfg),
        Some("openai-compatible".to_string()),
        None,
        None,
        None,
        None,
        None,
        true,
    );
    assert_eq!(provider_override.provider, "openai-compatible");
    assert_eq!(provider_override.base_url, "https://api.openai.com/v1");
    assert_eq!(provider_override.target_dims, None);
    assert_eq!(provider_override.timeout_ms, 150);
}
