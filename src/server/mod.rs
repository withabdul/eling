pub mod api;
mod routes;
mod state;

#[cfg(test)]
mod tests;

use std::io::Read;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use tiny_http::{Header, Request, Response, Server};

use crate::core::error::{ElingError, Result};
use crate::core::redact::RedactionConfig;

use routes::{handle_request, ApiError, ApiResponse};
use state::ServerState;

pub const DEFAULT_BIND: &str = "127.0.0.1:8787";
pub const MIN_TOKEN_CHARS: usize = 16;
pub const MAX_BODY_BYTES: u64 = 32 * 1024 * 1024;

const MIN_WORKERS: usize = 4;
const MAX_WORKERS: usize = 16;

pub struct ServeOptions {
    pub bind: String,
    pub token: String,
    pub db_path: PathBuf,
    pub redaction: RedactionConfig,
}

pub struct MemoryServer {
    listener: Arc<Server>,
    state: Arc<ServerState>,
}

impl MemoryServer {
    pub fn bind(options: ServeOptions) -> Result<Self> {
        let token = options.token.trim();
        if token.chars().count() < MIN_TOKEN_CHARS {
            return Err(ElingError::InvalidInput(format!(
                "server token must have at least {MIN_TOKEN_CHARS} characters; set ELING_SERVER_TOKEN"
            )));
        }
        let state = ServerState::new(options.db_path, token, options.redaction)?;
        let listener = Server::http(options.bind.as_str()).map_err(|err| {
            ElingError::Http(format!("failed to listen on {}: {err}", options.bind))
        })?;
        Ok(Self {
            listener: Arc::new(listener),
            state: Arc::new(state),
        })
    }

    pub fn local_addr(&self) -> String {
        self.listener
            .server_addr()
            .to_ip()
            .map(|addr| addr.to_string())
            .unwrap_or_default()
    }

    pub fn run(self) -> Result<()> {
        let mut workers = Vec::new();
        for index in 0..worker_count() {
            let listener = Arc::clone(&self.listener);
            let state = Arc::clone(&self.state);
            let worker = thread::Builder::new()
                .name(format!("eling-http-{index}"))
                .spawn(move || worker_loop(&listener, &state))?;
            workers.push(worker);
        }
        for worker in workers {
            if worker.join().is_err() {
                return Err(ElingError::Http("server worker stopped".to_string()));
            }
        }
        Ok(())
    }
}

fn worker_count() -> usize {
    thread::available_parallelism()
        .map_or(MIN_WORKERS, usize::from)
        .clamp(MIN_WORKERS, MAX_WORKERS)
}

fn worker_loop(listener: &Server, state: &Arc<ServerState>) {
    loop {
        match listener.recv() {
            Ok(request) => serve_request(state, request),
            Err(err) => {
                eprintln!("eling warning: failed to accept request: {err}");
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn serve_request(state: &Arc<ServerState>, mut request: Request) {
    let method = request.method().as_str().to_string();
    let path = request
        .url()
        .split('?')
        .next()
        .unwrap_or_default()
        .to_string();
    let authorization = request
        .headers()
        .iter()
        .find(|header| header.field.equiv("Authorization"))
        .map(|header| header.value.as_str().to_string());

    let handled = catch_unwind(AssertUnwindSafe(|| {
        handle_request(state, &method, &path, authorization.as_deref(), || {
            read_body(&mut request)
        })
    }));
    let response = handled.unwrap_or_else(|_| ApiError::internal().into_response());
    if let Err(err) = send_response(request, response) {
        eprintln!("eling warning: failed to send response for {method} {path}: {err}");
    }
}

fn read_body(request: &mut Request) -> std::result::Result<Vec<u8>, ApiError> {
    if request
        .body_length()
        .is_some_and(|length| length as u64 > MAX_BODY_BYTES)
    {
        return Err(ApiError::payload_too_large());
    }
    let mut body = Vec::new();
    request
        .as_reader()
        .take(MAX_BODY_BYTES + 1)
        .read_to_end(&mut body)
        .map_err(|err| ApiError::bad_request(format!("failed to read body: {err}")))?;
    if body.len() as u64 > MAX_BODY_BYTES {
        return Err(ApiError::payload_too_large());
    }
    Ok(body)
}

fn send_response(request: Request, api: ApiResponse) -> std::io::Result<()> {
    let mut response = Response::from_string(api.body.to_string()).with_status_code(api.status);
    let mut headers = vec![
        ("Content-Type", "application/json"),
        ("Cache-Control", "no-store"),
    ];
    if api.status == 401 {
        headers.push(("WWW-Authenticate", "Bearer"));
    }
    for (name, value) in headers {
        if let Ok(header) = Header::from_bytes(name, value) {
            response.add_header(header);
        }
    }
    request.respond(response)
}
