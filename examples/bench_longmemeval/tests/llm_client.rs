use crate::llm_client::{
    backoff_ms_for_status, normalize_thinking_level, parse_retry_after_ms, ChatClientConfig,
    ChatProvider, HttpChatClient,
};
use crate::resolve_max_tokens;

#[test]
fn normalizes_thinking_levels_and_resolves_provider_max_tokens() {
    assert_eq!(normalize_thinking_level(None).unwrap(), None);
    assert_eq!(normalize_thinking_level(Some("")).unwrap(), None);
    assert_eq!(normalize_thinking_level(Some("default")).unwrap(), None);
    assert_eq!(
        normalize_thinking_level(Some("none")).unwrap().as_deref(),
        Some("none")
    );
    assert_eq!(
        normalize_thinking_level(Some("low")).unwrap().as_deref(),
        Some("low")
    );
    assert_eq!(
        normalize_thinking_level(Some(" HIGH ")).unwrap().as_deref(),
        Some("high")
    );
    assert_eq!(
        normalize_thinking_level(Some("xhigh")).unwrap().as_deref(),
        Some("xhigh")
    );
    assert_eq!(
        normalize_thinking_level(Some("max")).unwrap().as_deref(),
        Some("max")
    );
    assert!(normalize_thinking_level(Some("ultra")).is_err());

    assert_eq!(
        resolve_max_tokens(None, ChatProvider::OpenAiCompatible, false, false),
        Some(512)
    );
    assert_eq!(
        resolve_max_tokens(None, ChatProvider::OpenAiCompatible, true, false),
        Some(32)
    );
    assert_eq!(
        resolve_max_tokens(None, ChatProvider::OpenAiCompatible, false, true),
        Some(4096)
    );
    assert_eq!(
        resolve_max_tokens(None, ChatProvider::OpenAiCompatible, true, true),
        Some(1024)
    );
    assert_eq!(
        resolve_max_tokens(None, ChatProvider::Gemini, false, false),
        Some(4096)
    );
    assert_eq!(
        resolve_max_tokens(None, ChatProvider::Gemini, true, false),
        Some(1024)
    );
    assert_eq!(
        resolve_max_tokens(Some(0), ChatProvider::Gemini, true, true),
        None
    );
    assert_eq!(
        resolve_max_tokens(Some(2048), ChatProvider::Gemini, true, true),
        Some(2048)
    );
}

#[test]
fn serializes_gemini_thinking_config_only_when_set() {
    let base_cfg = ChatClientConfig {
        provider: ChatProvider::Gemini,
        base_url: ChatProvider::Gemini.default_base_url().to_string(),
        model: "gemini-4-hydrogen".to_string(),
        api_key: Some("test-key".to_string()),
        timeout_ms: 10_000,
        temperature: 0.0,
        max_tokens: Some(4096),
        thinking_level: None,
        max_retries: 0,
    };
    let without_thinking = HttpChatClient::new(base_cfg.clone());
    let json_no_think =
        serde_json::to_value(without_thinking.build_gemini_request("sys", "usr")).unwrap();
    assert!(json_no_think["generationConfig"]
        .get("thinkingConfig")
        .is_none());
    assert_eq!(json_no_think["generationConfig"]["maxOutputTokens"], 4096);

    let with_thinking = HttpChatClient::new(ChatClientConfig {
        thinking_level: Some("low".to_string()),
        ..base_cfg
    });
    let json_think =
        serde_json::to_value(with_thinking.build_gemini_request("sys", "usr")).unwrap();
    assert_eq!(
        json_think["generationConfig"]["thinkingConfig"]["thinkingLevel"],
        "low"
    );
}

#[test]
fn serializes_openai_reasoning_effort_only_when_set() {
    let base_cfg = ChatClientConfig {
        provider: ChatProvider::OpenAiCompatible,
        base_url: "https://oni.lio.id/v1".to_string(),
        model: "deepseek-v4.1-flash-eoy-holiday".to_string(),
        api_key: Some("test-key".to_string()),
        timeout_ms: 10_000,
        temperature: 0.0,
        max_tokens: None,
        thinking_level: None,
        max_retries: 0,
    };
    let without_effort = HttpChatClient::new(base_cfg.clone());
    let json_no_effort =
        serde_json::to_value(without_effort.build_openai_request("sys", "usr")).unwrap();
    assert!(json_no_effort.get("reasoning_effort").is_none());
    assert!(json_no_effort.get("max_tokens").is_none());

    let with_effort = HttpChatClient::new(ChatClientConfig {
        thinking_level: Some("medium".to_string()),
        ..base_cfg
    });
    let json_effort = serde_json::to_value(with_effort.build_openai_request("sys", "usr")).unwrap();
    assert_eq!(json_effort["reasoning_effort"], "medium");
}

#[test]
fn parses_retry_after_and_computes_429_backoff() {
    assert_eq!(parse_retry_after_ms(None), None);
    assert_eq!(parse_retry_after_ms(Some("")), None);
    assert_eq!(parse_retry_after_ms(Some("invalid")), None);
    assert_eq!(parse_retry_after_ms(Some("5")), Some(5_000));
    assert_eq!(parse_retry_after_ms(Some("1.5")), Some(1_500));
    assert_eq!(parse_retry_after_ms(Some("0")), Some(500));
    assert_eq!(parse_retry_after_ms(Some("999")), Some(120_000));

    assert_eq!(backoff_ms_for_status(Some(429), 0, Some(5_000), 250), 5_250);
    assert_eq!(backoff_ms_for_status(Some(429), 0, None, 200), 2_200);
    assert_eq!(backoff_ms_for_status(Some(429), 5, None, 0), 60_000);
    assert_eq!(backoff_ms_for_status(Some(503), 5, None, 250), 30_250);
}
