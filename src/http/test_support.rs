use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub(crate) fn spawn_mock_http_server(
    status_line: &'static str,
    response_body: String,
) -> (String, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let addr = listener.local_addr().expect("read local addr");
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept client");
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut buf = Vec::new();
        let mut chunk = [0_u8; 1024];
        let mut header_end = None;
        let mut content_length: usize = 0;
        let mut is_chunked = false;

        while let Ok(read) = stream.read(&mut chunk) {
            if read == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..read]);
            if header_end.is_none() {
                if let Some(pos) = find_header_end(&buf) {
                    header_end = Some(pos);
                    let headers_str = String::from_utf8_lossy(&buf[..pos]);
                    content_length = parse_content_length(&headers_str);
                    is_chunked = has_chunked_encoding(&headers_str);
                }
            }
            if let Some(end) = header_end {
                if is_chunked {
                    if has_chunked_terminator(&buf[end..]) {
                        break;
                    }
                } else if buf.len() >= end + content_length {
                    break;
                }
            }
        }

        let reply = format!(
            "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
            response_body.len()
        );
        let _ = stream.write_all(reply.as_bytes());
        let _ = stream.flush();

        if let Some(end) = header_end {
            if is_chunked {
                let headers = String::from_utf8_lossy(&buf[..end]);
                let decoded = decode_chunked_body(&buf[end..]);
                return format!("{headers}{}", String::from_utf8_lossy(&decoded));
            }
        }
        String::from_utf8_lossy(&buf).to_string()
    });
    (format!("http://{addr}"), handle)
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| pos + 4)
}

fn parse_content_length(headers: &str) -> usize {
    for line in headers.lines() {
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                return value.trim().parse::<usize>().unwrap_or(0);
            }
        }
    }
    0
}

fn has_chunked_encoding(headers: &str) -> bool {
    for line in headers.lines() {
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("transfer-encoding")
                && value.to_ascii_lowercase().contains("chunked")
            {
                return true;
            }
        }
    }
    false
}

fn has_chunked_terminator(body: &[u8]) -> bool {
    body == b"0\r\n\r\n" || body.windows(5).any(|w| w == b"0\r\n\r\n")
}

fn decode_chunked_body(mut raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(pos) = raw.windows(2).position(|w| w == b"\r\n") {
        let size_line = String::from_utf8_lossy(&raw[..pos]);
        let size_hex = size_line.split(';').next().unwrap_or("").trim();
        let Ok(size) = usize::from_str_radix(size_hex, 16) else {
            break;
        };
        raw = &raw[pos + 2..];
        if size == 0 || raw.len() < size {
            break;
        }
        out.extend_from_slice(&raw[..size]);
        raw = &raw[size..];
        if raw.starts_with(b"\r\n") {
            raw = &raw[2..];
        }
    }
    out
}
