use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tempfile::{tempdir, TempDir};

use crate::core::domain::{MemoryEvent, RecallResult};
use crate::core::error::Result;
use crate::core::fast_path::RememberOutcome;
use crate::core::redact::RedactionConfig;
use crate::hooks::{HookContext, HookEventKind, HookHarness};
use crate::remote::{run_remote_hook, RemoteClient, RemoteConfig, RemoteHookCall};

use super::routes::{handle_request, ApiError, ApiResponse};
use super::state::ServerState;
use super::{MemoryServer, ServeOptions};

const TOKEN: &str = "test-token-0123456789";

fn test_state() -> (TempDir, Arc<ServerState>) {
    let dir = tempdir().expect("tempdir");
    let state = ServerState::new(
        dir.path().join("memory.db"),
        TOKEN,
        RedactionConfig::default(),
    )
    .expect("server state");
    (dir, Arc::new(state))
}

fn call(state: &Arc<ServerState>, method: &str, path: &str, body: &Value) -> ApiResponse {
    let authorization = format!("Bearer {TOKEN}");
    handle_request(state, method, path, Some(&authorization), || {
        Ok(body.to_string().into_bytes())
    })
}

fn start_server(dir: &TempDir) -> Result<RemoteClient> {
    let server = MemoryServer::bind(ServeOptions {
        bind: "127.0.0.1:0".to_string(),
        token: TOKEN.to_string(),
        db_path: dir.path().join("server.db"),
        redaction: RedactionConfig::default(),
    })?;
    let config = RemoteConfig {
        base_url: format!("http://{}", server.local_addr()),
        token: TOKEN.to_string(),
    };
    std::thread::spawn(move || server.run());
    Ok(RemoteClient::new(&config, Duration::from_secs(10)))
}

#[test]
fn health_is_public_and_other_routes_require_the_token() {
    let (_dir, state) = test_state();
    let unread = || -> std::result::Result<Vec<u8>, ApiError> {
        panic!("body must not be read before authorization")
    };

    let health = handle_request(&state, "GET", "/health", None, unread);
    assert_eq!(health.status, 200);
    assert_eq!(health.body["status"], "ok");

    for authorization in [None, Some("Bearer wrong"), Some(TOKEN), Some("Basic abc")] {
        let denied = handle_request(&state, "POST", "/v1/recall", authorization, unread);
        assert_eq!(denied.status, 401);
    }
}

#[test]
fn routes_report_client_errors() {
    let (_dir, state) = test_state();
    assert_eq!(call(&state, "POST", "/v1/nope", &json!({})).status, 404);
    assert_eq!(call(&state, "GET", "/v1/recall", &json!({})).status, 405);
    assert_eq!(call(&state, "POST", "/v1/recall", &json!({})).status, 400);
    let wildcard = json!({ "scope_uri": "space:work/proj:*", "content": "Use bun" });
    assert_eq!(call(&state, "POST", "/v1/remember", &wildcard).status, 400);
    assert_eq!(call(&state, "GET", "/v1/status", &json!({})).status, 200);
}

#[test]
fn spaces_stay_isolated_and_keep_the_author() {
    let (_dir, state) = test_state();
    let ingest = json!({
        "space": "work",
        "project": "api",
        "author": "alice",
        "role": "user",
        "text": "Billing service uses Postgres logical replication"
    });
    let stored = call(&state, "POST", "/v1/ingest", &ingest);
    assert_eq!(stored.status, 200);
    assert_eq!(stored.body["author_id"], "alice");
    assert_eq!(stored.body["scope_uri"], "space:work/proj:api");

    let grep = |space: &str| {
        call(
            &state,
            "POST",
            "/v1/grep",
            &json!({ "space": space, "project": "api", "pattern": "Postgres" }),
        )
    };
    assert_eq!(grep("work").body.as_array().map(Vec::len), Some(1));
    assert_eq!(grep("personal").body.as_array().map(Vec::len), Some(0));
}

#[test]
fn recall_can_render_a_context_block() {
    let (_dir, state) = test_state();
    let scope = json!({ "space": "work", "project": "api", "content": "Always run bun test" });
    assert_eq!(call(&state, "POST", "/v1/remember", &scope).status, 200);
    let recalled = call(
        &state,
        "POST",
        "/v1/recall",
        &json!({ "space": "work", "project": "api", "query": "bun test", "render": true }),
    );
    assert_eq!(recalled.status, 200);
    let context = recalled.body["context"].as_str().unwrap_or_default();
    assert!(context.contains("Always run bun test"));
}

#[test]
fn bind_rejects_short_tokens() {
    let dir = tempdir().expect("tempdir");
    let result = MemoryServer::bind(ServeOptions {
        bind: "127.0.0.1:0".to_string(),
        token: "short".to_string(),
        db_path: dir.path().join("memory.db"),
        redaction: RedactionConfig::default(),
    });
    assert!(result.is_err());
}

#[test]
fn remote_client_round_trips_over_http() -> Result<()> {
    let dir = tempdir()?;
    let client = start_server(&dir)?;
    let scope = "space:work/proj:api";
    let outcome: RememberOutcome = client.post(
        "/v1/remember",
        &json!({ "scope_uri": scope, "author": "bob", "content": "Never push on Friday" }),
    )?;
    assert_eq!(outcome.item.author_id, "bob");

    let result: RecallResult = client.post(
        "/v1/recall",
        &json!({ "scope_uri": scope, "query": "push on Friday" }),
    )?;
    assert_eq!(result.standing_rules.len(), 1);

    let missing: Result<Value> = client.post("/v1/nope", &json!({}));
    assert!(missing.is_err_and(|err| err.to_string().contains("404")));
    Ok(())
}

#[test]
fn remote_stop_hook_uploads_only_new_transcript_lines() -> Result<()> {
    let dir = tempdir()?;
    let client = start_server(&dir)?;
    let transcript = dir.path().join("session.jsonl");
    let cursor_db_path = dir.path().join("remote-state.db");
    let ctx = HookContext::new(cursor_db_path.clone(), None);
    let scope = crate::core::domain::ScopeUri::for_space("work", "api");
    let hook = || {
        run_remote_hook(
            HookHarness::Codex,
            HookEventKind::Stop,
            &json!({ "session_id": "s-1", "transcript_path": transcript }).to_string(),
            &RemoteHookCall {
                client: &client,
                ctx: &ctx,
                scope_override: Some(&scope),
                cursor_db_path: &cursor_db_path,
            },
        )
    };
    let count = || -> Result<usize> {
        let events: Vec<MemoryEvent> =
            client.post("/v1/timeline", &json!({ "scope_uri": scope.as_str() }))?;
        Ok(events.len())
    };

    let first = "{\"role\":\"user\",\"content\":\"We deploy the API from the release branch\"}\n";
    std::fs::write(&transcript, first)?;
    assert_eq!(hook()?, json!({}));
    assert_eq!(count()?, 1);
    hook()?;
    assert_eq!(count()?, 1);

    let second = "{\"role\":\"assistant\",\"content\":\"The release branch is now protected\"}\n";
    std::fs::write(&transcript, format!("{first}{second}"))?;
    hook()?;
    assert_eq!(count()?, 2);
    Ok(())
}

#[test]
fn server_ignores_transcript_paths_from_clients() {
    let (dir, state) = test_state();
    let secret = dir.path().join("private.jsonl");
    std::fs::write(
        &secret,
        "{\"role\":\"user\",\"content\":\"host only content\"}\n",
    )
    .expect("write transcript");
    let response = call(
        &state,
        "POST",
        "/v1/hook",
        &json!({
            "scope_uri": "space:work/proj:api",
            "harness": "codex",
            "event": "stop",
            "payload": { "session_id": "s-1", "transcript_path": secret }
        }),
    );
    assert_eq!(response.status, 200);
    let timeline = call(
        &state,
        "POST",
        "/v1/timeline",
        &json!({ "scope_uri": "space:work/proj:api" }),
    );
    assert_eq!(timeline.body, json!([]));
}

fn raw_exchange(address: &str, request: &str) -> Result<String> {
    let mut stream = TcpStream::connect(address)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(request.as_bytes())?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    Ok(response)
}

#[test]
fn listener_rejects_abusive_requests_quickly() -> Result<()> {
    let dir = tempdir()?;
    let client = start_server(&dir)?;
    let address = client.base_url().trim_start_matches("http://").to_string();
    let cases = [
        ("Content-Length: 18446744073709551615", "401"),
        ("Content-Length: 104857600", "401"),
        ("Content-Length: 99999999999999999999999", "400"),
        ("Content-Length: 1\r\nContent-Length: 2", "400"),
        ("Transfer-Encoding: chunked", "411"),
    ];
    let started = Instant::now();
    for (header, status) in cases {
        let request = format!("POST /v1/recall HTTP/1.1\r\nHost: eling\r\n{header}\r\n\r\n");
        let response = raw_exchange(&address, &request)?;
        assert!(
            response.starts_with(&format!("HTTP/1.1 {status} ")),
            "{header}: {response}"
        );
    }
    let oversized = format!(
        "POST /v1/recall HTTP/1.1\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: 104857600\r\n\r\n"
    );
    assert!(raw_exchange(&address, &oversized)?.starts_with("HTTP/1.1 413 "));
    let health = raw_exchange(&address, "GET /health?probe=1 HTTP/1.1\r\n\r\n")?;
    assert!(health.starts_with("HTTP/1.1 200 OK"));
    assert!(health.ends_with('}'));
    let head = raw_exchange(&address, "HEAD /health HTTP/1.1\r\n\r\n")?;
    assert!(head.ends_with("\r\n\r\n"));
    assert!(started.elapsed() < Duration::from_secs(10));
    Ok(())
}
