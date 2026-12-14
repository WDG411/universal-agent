//! Zero-dependency HTTP/1.1 blocking TCP server, chunked body reader, and SSE streaming bridge.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::http::GatewayApp;
use crate::http_wire::{HttpRequest, HttpResponse};
use crate::json::parse_json;

const MAX_CONCURRENT_CONNECTIONS: usize = 256;
const MAX_HTTP_BODY_BYTES: usize = 16 * 1024 * 1024;
const HTTP_READ_TIMEOUT_SECS: u64 = 30;
const HTTP_WRITE_TIMEOUT_SECS: u64 = 600;

struct ConnectionGuard(Arc<AtomicUsize>);

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(crate) fn write_http_chunk(stream: &mut TcpStream, data: &str) -> std::io::Result<()> {
    if data.is_empty() {
        return Ok(());
    }
    let header = format!("{:x}\r\n", data.len());
    stream.write_all(header.as_bytes())?;
    stream.write_all(data.as_bytes())?;
    stream.write_all(b"\r\n")?;
    stream.flush()
}

fn resolve_live_chat_stream_conv_id(req: &HttpRequest) -> Option<String> {
    if req.method != "POST" {
        return None;
    }
    let path = req.path.split('?').next().unwrap_or(&req.path);
    if path == "/api/chat/stream" {
        let json = parse_json(&req.body).ok()?;
        let conv_id = json
            .get_str("thread_id")
            .or_else(|| json.get_str("conversation_id"))
            .unwrap_or("")
            .trim();
        if conv_id.is_empty() {
            return None;
        }
        return Some(conv_id.to_string());
    }
    if let Some(rest) = path.strip_prefix("/api/conversations/") {
        let segs: Vec<&str> = rest.split('/').collect();
        if matches!(segs.as_slice(), [conv_id, "messages" | "messages:stream"] if !conv_id.is_empty())
        {
            return Some(segs[0].to_string());
        }
    }
    None
}

fn write_http_response(stream: &mut TcpStream, resp: &HttpResponse) -> std::io::Result<()> {
    let mut extra_hdrs = String::new();
    for (k, v) in &resp.extra_headers {
        extra_hdrs.push_str(k);
        extra_hdrs.push_str(": ");
        extra_hdrs.push_str(v);
        extra_hdrs.push_str("\r\n");
    }
    let body_bytes: &[u8] = match resp.raw_body.as_deref() {
        Some(b) => b,
        None => resp.body.as_bytes(),
    };
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n",
        resp.status,
        HttpResponse::reason_phrase(resp.status),
        resp.content_type,
        body_bytes.len(),
        extra_hdrs,
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body_bytes)?;
    stream.flush()?;
    let _ = stream.shutdown(std::net::Shutdown::Write);
    Ok(())
}

/// Minimal pure-std HTTP/1.1 blocking server loop for the standalone binary entry point.
pub fn serve_blocking(app: Arc<GatewayApp>) -> std::io::Result<()> {
    let listener = TcpListener::bind(&app.config.gateway_listen_addr)?;
    let active_conns = Arc::new(AtomicUsize::new(0));
    for incoming in listener.incoming() {
        if let Ok(mut stream) = incoming {
            let prev = active_conns.fetch_add(1, Ordering::AcqRel);
            if prev >= MAX_CONCURRENT_CONNECTIONS {
                active_conns.fetch_sub(1, Ordering::AcqRel);
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                let resp = HttpResponse::error(
                    503,
                    "SERVER_BUSY",
                    "gateway concurrent connection limit reached",
                );
                let _ = write_http_response(&mut stream, &resp);
                continue;
            }
            let app_ref = app.clone();
            let guard = ConnectionGuard(active_conns.clone());
            std::thread::spawn(move || {
                let _guard = guard;
                let _ = handle_tcp_connection(stream, &app_ref);
            });
        }
    }
    Ok(())
}

pub(crate) fn read_chunked_body<R: BufRead>(reader: &mut R, max_bytes: usize) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let mut size_line = String::new();
        if reader.read_line(&mut size_line)? == 0 {
            break;
        }
        let hex = size_line
            .trim()
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let chunk_len = usize::from_str_radix(hex, 16).unwrap_or(0);
        if chunk_len == 0 {
            // Drain trailing headers until empty line
            loop {
                let mut trailer = String::new();
                if reader.read_line(&mut trailer)? == 0 {
                    break;
                }
                if trailer.trim_end_matches(&['\r', '\n'][..]).is_empty() {
                    break;
                }
            }
            break;
        }
        if out.len().saturating_add(chunk_len) > max_bytes {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "PAYLOAD_TOO_LARGE",
            ));
        }
        let mut chunk = vec![0u8; chunk_len];
        reader.read_exact(&mut chunk)?;
        out.extend_from_slice(&chunk);
        let mut crlf = String::new();
        let _ = reader.read_line(&mut crlf);
    }
    Ok(out)
}

fn handle_tcp_connection(mut stream: TcpStream, app: &GatewayApp) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(HTTP_READ_TIMEOUT_SECS)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(HTTP_WRITE_TIMEOUT_SECS)));
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(());
    }
    let mut req = HttpRequest::new(parts[0], parts[1]);

    let mut content_length: usize = 0;
    let mut is_chunked = false;
    let mut expect_continue = false;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key_lc = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key_lc == "content-length" {
                content_length = val.parse().unwrap_or(0);
            } else if key_lc == "transfer-encoding" && val.to_ascii_lowercase().contains("chunked") {
                is_chunked = true;
            } else if key_lc == "expect" && val.eq_ignore_ascii_case("100-continue") {
                expect_continue = true;
            }
            req.headers.insert(key_lc, val);
        }
    }

    if expect_continue {
        let _ = stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
        let _ = stream.flush();
    }

    if is_chunked {
        match read_chunked_body(&mut reader, MAX_HTTP_BODY_BYTES) {
            Ok(buf) => {
                req.body = String::from_utf8_lossy(&buf).to_string();
            }
            Err(err) if err.kind() == std::io::ErrorKind::InvalidData => {
                let resp = HttpResponse::error(
                    413,
                    "PAYLOAD_TOO_LARGE",
                    "request body exceeds gateway limit",
                );
                return write_http_response(&mut stream, &resp);
            }
            Err(err) => return Err(err),
        }
    } else if content_length > MAX_HTTP_BODY_BYTES {
        let resp = HttpResponse::error(
            413,
            "PAYLOAD_TOO_LARGE",
            "request body exceeds gateway limit",
        );
        return write_http_response(&mut stream, &resp);
    } else if content_length > 0 {
        let mut buf = vec![0u8; content_length];
        reader.read_exact(&mut buf)?;
        req.body = String::from_utf8_lossy(&buf).to_string();
    }

    if let Some(conv_id) = resolve_live_chat_stream_conv_id(&req) {
        let live_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            app.handle_stream_message_live(&req, &conv_id, &mut stream)
        }));
        match live_res {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(resp)) => return write_http_response(&mut stream, &resp),
            Err(_) => {
                let resp =
                    HttpResponse::error(500, "INTERNAL_ERROR", "gateway stream handler panicked");
                return write_http_response(&mut stream, &resp);
            }
        }
    }

    let resp = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        app.handle_request(&req)
    })) {
        Ok(r) => r,
        Err(_) => HttpResponse::error(500, "INTERNAL_ERROR", "gateway request handler panicked"),
    };
    if req.path.starts_with("/api/auth/") || resp.status >= 500 {
        eprintln!("[http] {} {} -> {}", req.method, req.path, resp.status);
    }
    write_http_response(&mut stream, &resp)
}

