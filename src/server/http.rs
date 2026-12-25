use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::time::{Duration, Instant};

use super::routes::{ApiError, ApiResponse};

pub(super) const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;

const MAX_HEAD_BYTES: usize = 16 * 1024;
const MAX_HEADERS: usize = 64;
const READ_CHUNK_BYTES: usize = 16 * 1024;
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);
const BODY_TIMEOUT: Duration = Duration::from_secs(60);
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
const DRAIN_TIMEOUT: Duration = Duration::from_secs(1);

type HttpResult<T> = std::result::Result<T, ApiError>;

#[derive(Debug)]
pub(super) struct RequestHead {
    pub(super) method: String,
    pub(super) path: String,
    pub(super) authorization: Option<String>,
    content_length: usize,
    expects_continue: bool,
}

pub(super) struct Connection {
    stream: TcpStream,
    buffered: Vec<u8>,
    has_unread_input: bool,
}

impl Connection {
    pub(super) fn new(stream: TcpStream) -> std::io::Result<Self> {
        stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
        stream.set_nodelay(true)?;
        Ok(Self {
            stream,
            buffered: Vec::new(),
            has_unread_input: true,
        })
    }

    pub(super) fn read_head(&mut self) -> HttpResult<Option<RequestHead>> {
        let deadline = Instant::now() + HEAD_TIMEOUT;
        loop {
            if let Some((head, head_len)) = parse_head(&self.buffered)? {
                self.buffered.drain(..head_len);
                self.has_unread_input = head.content_length > 0;
                return Ok(Some(head));
            }
            if self.buffered.len() > MAX_HEAD_BYTES {
                return Err(ApiError::new(431, "request headers are too large"));
            }
            if self.read_chunk(deadline)? == 0 {
                self.has_unread_input = false;
                return if self.buffered.is_empty() {
                    Ok(None)
                } else {
                    Err(ApiError::bad_request("incomplete request"))
                };
            }
        }
    }

    pub(super) fn read_body(&mut self, head: &RequestHead) -> HttpResult<Vec<u8>> {
        if head.content_length > MAX_BODY_BYTES {
            return Err(ApiError::payload_too_large());
        }
        if head.expects_continue && self.buffered.len() < head.content_length {
            self.stream
                .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
                .map_err(|_| ApiError::bad_request("connection closed"))?;
        }
        let deadline = Instant::now() + BODY_TIMEOUT;
        while self.buffered.len() < head.content_length {
            if self.read_chunk(deadline)? == 0 {
                return Err(ApiError::bad_request("incomplete request body"));
            }
        }
        self.has_unread_input = false;
        let mut body = std::mem::take(&mut self.buffered);
        body.truncate(head.content_length);
        Ok(body)
    }

    pub(super) fn respond(
        mut self,
        response: &ApiResponse,
        include_body: bool,
    ) -> std::io::Result<()> {
        let body = response.body.to_string();
        let challenge = if response.status == 401 {
            "WWW-Authenticate: Bearer\r\n"
        } else {
            ""
        };
        let mut message = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\n{challenge}Connection: close\r\n\r\n",
            response.status,
            reason_phrase(response.status),
            body.len(),
        );
        if include_body {
            message.push_str(&body);
        }
        self.stream.write_all(message.as_bytes())?;
        self.stream.flush()?;
        self.stream.shutdown(Shutdown::Write)?;
        if self.has_unread_input {
            self.drain();
        }
        Ok(())
    }

    fn drain(&mut self) {
        let deadline = Instant::now() + DRAIN_TIMEOUT;
        loop {
            self.buffered.clear();
            if !matches!(self.read_chunk(deadline), Ok(count) if count > 0) {
                return;
            }
        }
    }

    fn read_chunk(&mut self, deadline: Instant) -> HttpResult<usize> {
        let mut chunk = [0u8; READ_CHUNK_BYTES];
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(ApiError::new(408, "request timed out"));
            }
            let read = self
                .stream
                .set_read_timeout(Some(remaining))
                .and_then(|()| self.stream.read(&mut chunk));
            match read {
                Ok(count) => {
                    self.buffered.extend_from_slice(&chunk[..count]);
                    return Ok(count);
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => {}
                Err(err) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    return Err(ApiError::new(408, "request timed out"));
                }
                Err(err) => {
                    return Err(ApiError::bad_request(format!(
                        "failed to read request: {err}"
                    )));
                }
            }
        }
    }
}

fn parse_head(buffer: &[u8]) -> HttpResult<Option<(RequestHead, usize)>> {
    let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
    let mut request = httparse::Request::new(&mut headers);
    let status = request
        .parse(buffer)
        .map_err(|err| ApiError::bad_request(format!("invalid request: {err}")))?;
    let httparse::Status::Complete(head_len) = status else {
        return Ok(None);
    };

    let mut authorization = None;
    let mut content_length = None;
    let mut expects_continue = false;
    for header in request.headers.iter() {
        if header.name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(ApiError::new(411, "Content-Length is required"));
        } else if header.name.eq_ignore_ascii_case("content-length") {
            let parsed = parse_content_length(header.value)?;
            if content_length.replace(parsed).is_some() {
                return Err(ApiError::bad_request("duplicate Content-Length"));
            }
        } else if header.name.eq_ignore_ascii_case("authorization") {
            authorization = std::str::from_utf8(header.value)
                .ok()
                .map(ToString::to_string);
        } else if header.name.eq_ignore_ascii_case("expect") {
            expects_continue = header.value.eq_ignore_ascii_case(b"100-continue");
        }
    }

    let target = request.path.unwrap_or_default();
    let path = target.split('?').next().unwrap_or_default();
    Ok(Some((
        RequestHead {
            method: request.method.unwrap_or_default().to_string(),
            path: path.to_string(),
            authorization,
            content_length: content_length.unwrap_or(0),
            expects_continue,
        },
        head_len,
    )))
}

fn parse_content_length(raw: &[u8]) -> HttpResult<usize> {
    std::str::from_utf8(raw)
        .ok()
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| ApiError::bad_request("invalid Content-Length"))
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        411 => "Length Required",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    }
}
