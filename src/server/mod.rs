pub mod api;
mod http;
mod routes;
mod state;

#[cfg(test)]
mod tests;

use std::net::{TcpListener, TcpStream};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::core::error::{ElingError, Result};
use crate::core::redact::RedactionConfig;

use http::Connection;
use routes::{handle_request, ApiError};
use state::ServerState;

pub const DEFAULT_BIND: &str = "127.0.0.1:8787";
pub const MIN_TOKEN_CHARS: usize = 16;

const MAX_CONNECTIONS: usize = 64;

pub struct ServeOptions {
    pub bind: String,
    pub token: String,
    pub db_path: PathBuf,
    pub redaction: RedactionConfig,
}

pub struct MemoryServer {
    listener: TcpListener,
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
        let listener = TcpListener::bind(options.bind.as_str()).map_err(|err| {
            ElingError::Http(format!("failed to listen on {}: {err}", options.bind))
        })?;
        Ok(Self {
            listener,
            state: Arc::new(state),
        })
    }

    pub fn local_addr(&self) -> String {
        self.listener
            .local_addr()
            .map(|addr| addr.to_string())
            .unwrap_or_default()
    }

    pub fn run(self) -> Result<()> {
        let active = Arc::new(AtomicUsize::new(0));
        loop {
            match self.listener.accept() {
                Ok((stream, _)) => accept_connection(&self.state, &active, stream),
                Err(err) => {
                    eprintln!("eling warning: failed to accept connection: {err}");
                    thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }
}

struct ConnectionSlot(Arc<AtomicUsize>);

impl ConnectionSlot {
    fn acquire(active: &Arc<AtomicUsize>) -> Option<Self> {
        let slot = Self(Arc::clone(active));
        (active.fetch_add(1, Ordering::SeqCst) < MAX_CONNECTIONS).then_some(slot)
    }
}

impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn accept_connection(state: &Arc<ServerState>, active: &Arc<AtomicUsize>, stream: TcpStream) {
    let Some(slot) = ConnectionSlot::acquire(active) else {
        eprintln!("eling warning: connection limit reached; connection closed");
        return;
    };
    let state = Arc::clone(state);
    let spawned = thread::Builder::new()
        .name("eling-http".to_string())
        .spawn(move || {
            let _slot = slot;
            if let Err(err) = serve_connection(&state, stream) {
                eprintln!("eling warning: connection failed: {err}");
            }
        });
    if let Err(err) = spawned {
        eprintln!("eling warning: failed to start connection thread: {err}");
    }
}

fn serve_connection(state: &Arc<ServerState>, stream: TcpStream) -> std::io::Result<()> {
    let mut connection = Connection::new(stream)?;
    let head = match connection.read_head() {
        Ok(Some(head)) => head,
        Ok(None) => return Ok(()),
        Err(err) => return connection.respond(&err.into_response(), true),
    };
    let handled = catch_unwind(AssertUnwindSafe(|| {
        handle_request(
            state,
            &head.method,
            &head.path,
            head.authorization.as_deref(),
            || connection.read_body(&head),
        )
    }));
    let response = handled.unwrap_or_else(|_| ApiError::internal().into_response());
    connection.respond(&response, head.method != "HEAD")
}
