//! Async HTTP server built on `axum 0.8` + `tokio`, with graceful shutdown,
//! a pure in-memory `ChannelWriter` SSE bridge for live chat turns, and
//! long-lived Redis-backed SSE streaming for `/api/knowledge/events`.

use std::io::{self, BufRead, Write};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body, Bytes};
use axum::extract::{Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Router;
use futures_util::stream;

use crate::http::GatewayApp;
use crate::http_wire::{HttpRequest, HttpResponse};
use crate::json::parse_json;

const MAX_HTTP_BODY_BYTES: usize = 16 * 1024 * 1024;
const SSE_CHANNEL_CAPACITY: usize = 32;
const MAX_BRIDGE_HEADER_BYTES: usize = 64 * 1024;
const KNOWLEDGE_SSE_POLL_INTERVAL_MS: u64 = 400;
const KNOWLEDGE_SSE_KEEPALIVE_SECS: u64 = 15;

pub(crate) fn write_http_chunk<W: Write>(stream: &mut W, data: &str) -> io::Result<()> {
    if data.is_empty() {
        return Ok(());
    }
    let header = format!("{:x}\r\n", data.len());
    stream.write_all(header.as_bytes())?;
    stream.write_all(data.as_bytes())?;
    stream.write_all(b"\r\n")?;
    stream.flush()
}

#[allow(dead_code)]
pub(crate) fn read_chunked_body<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> io::Result<Vec<u8>> {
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
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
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
        if matches!(
            segs.as_slice(),
            [conv_id, "messages" | "messages:stream"] | [conv_id, "messages", "stream"]
                if !conv_id.is_empty()
        ) {
            return Some(segs[0].to_string());
        }
    }
    None
}

/// Multi-threaded Tokio + Axum 0.8 HTTP server entry point with graceful shutdown.
pub fn serve_blocking(app: Arc<GatewayApp>) -> io::Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    runtime.block_on(async move {
        let listen_addr = app.config.gateway_listen_addr.clone();
        let listener = tokio::net::TcpListener::bind(&listen_addr).await?;
        let router = Router::new()
            .fallback(handle_axum_request)
            .with_state(app);

        axum::serve(listener, router)
            .with_graceful_shutdown(shutdown_signal())
            .await
    })
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            eprintln!("[http] failed to install Ctrl+C handler: {err}");
            std::future::pending::<()>().await;
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(err) => {
                eprintln!("[http] failed to install SIGTERM handler: {err}");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
    eprintln!("[http] shutdown signal received, draining active connections");
}

async fn handle_axum_request(State(app): State<Arc<GatewayApp>>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let method = parts.method.as_str().to_string();
    let path = parts
        .uri
        .path_and_query()
        .map(|pq| pq.as_str().to_string())
        .unwrap_or_else(|| "/".to_string());

    let mut http_req = HttpRequest::new(&method, &path);
    for (name, value) in &parts.headers {
        if let Ok(v) = value.to_str() {
            let key = name.as_str().to_ascii_lowercase();
            if key == "cookie" {
                http_req
                    .headers
                    .entry(key)
                    .and_modify(|existing| {
                        existing.push_str("; ");
                        existing.push_str(v);
                    })
                    .or_insert_with(|| v.to_string());
            } else {
                http_req.headers.insert(key, v.to_string());
            }
        }
    }

    let body_bytes = match to_bytes(body, MAX_HTTP_BODY_BYTES).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return to_axum_response(HttpResponse::error(
                413,
                "PAYLOAD_TOO_LARGE",
                "request body exceeds gateway limit",
            ));
        }
    };
    if !body_bytes.is_empty() {
        http_req.raw_body = body_bytes.to_vec();
        let content_type = http_req
            .header("content-type")
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if !content_type.starts_with("multipart/form-data")
            && !content_type.starts_with("application/octet-stream")
        {
            http_req.body = String::from_utf8_lossy(&body_bytes).into_owned();
        }
    }

    let clean_path = http_req.path.split('?').next().unwrap_or(&http_req.path);
    if http_req.method == "GET" && clean_path == "/api/knowledge/events" {
        return stream_knowledge_events(app, http_req).await;
    }

    if let Some(conv_id) = resolve_live_chat_stream_conv_id(&http_req) {
        return stream_live_chat(app, http_req, conv_id).await;
    }

    let log_method = http_req.method.clone();
    let log_path = http_req.path.clone();
    let resp = match tokio::task::spawn_blocking(move || {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            app.handle_request(&http_req)
        }))
    })
    .await
    {
        Ok(Ok(r)) => r,
        Ok(Err(_)) => {
            HttpResponse::error(500, "INTERNAL_ERROR", "gateway request handler panicked")
        }
        Err(_) => HttpResponse::error(500, "INTERNAL_ERROR", "gateway request task failed"),
    };

    if log_path.starts_with("/api/auth/") || resp.status >= 500 {
        eprintln!("[http] {} {} -> {}", log_method, log_path, resp.status);
    }
    to_axum_response(resp)
}

fn to_axum_response(resp: HttpResponse) -> Response {
    let status = StatusCode::from_u16(resp.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let body_bytes: Vec<u8> = match resp.raw_body {
        Some(b) => b,
        None => resp.body.into_bytes(),
    };
    let mut response = Response::new(Body::from(body_bytes));
    *response.status_mut() = status;

    let headers = response.headers_mut();
    if let Ok(ct) = HeaderValue::from_str(&resp.content_type) {
        headers.insert(CONTENT_TYPE, ct);
    }
    for (k, v) in &resp.extra_headers {
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            headers.append(name, val);
        }
    }
    response
}

fn sse_response_from_rx(rx: tokio::sync::mpsc::Receiver<Result<Bytes, io::Error>>) -> Response {
    let body_stream = stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    });
    let mut response = Response::new(Body::from_stream(body_stream));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    response
}

/// Pure in-memory `std::io::Write` adapter pushing written chunks directly into a bounded
/// `tokio::sync::mpsc::Sender<Bytes>` without allocating any loopback TCP sockets.
struct ChannelWriter {
    tx: tokio::sync::mpsc::Sender<Bytes>,
}

impl Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.tx
            .blocking_send(Bytes::copy_from_slice(buf))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "SSE client disconnected"))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Bridges `GatewayApp::handle_stream_message_live` onto an async `axum::body::Body` stream
/// via an in-memory [`ChannelWriter`] so Tokio worker threads are never blocked and no
/// loopback TCP sockets are consumed.
async fn stream_live_chat(app: Arc<GatewayApp>, http_req: HttpRequest, conv_id: String) -> Response {
    let (raw_tx, mut raw_rx) = tokio::sync::mpsc::channel::<Bytes>(SSE_CHANNEL_CAPACITY);
    let mut writer = ChannelWriter { tx: raw_tx };

    let handle = tokio::task::spawn_blocking(move || {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            app.handle_stream_message_live(&http_req, &conv_id, &mut writer)
        }))
    });

    // Wait for either the HTTP/1.1 SSE headers (stream started) or EOF (pre-stream error/panic).
    let mut buf = Vec::with_capacity(4096);
    let header_end = loop {
        if let Some(pos) = find_header_end(&buf) {
            break Some(pos);
        }
        match raw_rx.recv().await {
            Some(chunk) => {
                buf.extend_from_slice(&chunk);
                if buf.len() > MAX_BRIDGE_HEADER_BYTES {
                    break None;
                }
            }
            None => break None,
        }
    };

    let Some(body_start) = header_end else {
        drop(raw_rx);
        return match handle.await {
            Ok(Ok(Err(resp))) => to_axum_response(resp),
            Ok(Err(_)) => to_axum_response(HttpResponse::error(
                500,
                "INTERNAL_ERROR",
                "gateway stream handler panicked",
            )),
            Ok(Ok(Ok(()))) => to_axum_response(HttpResponse::error(
                500,
                "INTERNAL_ERROR",
                "gateway stream ended before sending headers",
            )),
            Err(_) => to_axum_response(HttpResponse::error(
                500,
                "INTERNAL_ERROR",
                "gateway stream task failed",
            )),
        };
    };

    // Strip the HTTP/1.1 response head and stream decoded chunked SSE frames to Axum.
    buf.drain(..body_start);
    drop(handle);

    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, io::Error>>(SSE_CHANNEL_CAPACITY);
    tokio::spawn(pump_chunked_sse(raw_rx, buf, tx));

    sse_response_from_rx(rx)
}

/// Long-lived Axum SSE stream for `GET /api/knowledge/events`.
/// Authenticates the caller, sends an immediate `ready` event, then incrementally tails
/// `stream:knowledge:{uid}` from Redis with 15s keepalive heartbeats until disconnect.
async fn stream_knowledge_events(app: Arc<GatewayApp>, http_req: HttpRequest) -> Response {
    let app_auth = app.clone();
    let req_auth = http_req.clone();
    let principal = match tokio::task::spawn_blocking(move || app_auth.authenticate(&req_auth)).await
    {
        Ok(Ok(p)) => p,
        Ok(Err(resp)) => return to_axum_response(resp),
        Err(_) => {
            return to_axum_response(HttpResponse::error(
                500,
                "INTERNAL_ERROR",
                "knowledge events authentication task failed",
            ));
        }
    };

    let stream_key = format!("stream:knowledge:{}", principal.user_id);
    let mut last_id: Option<String> = http_req
        .header("last-event-id")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, io::Error>>(SSE_CHANNEL_CAPACITY);
    tokio::spawn(async move {
        if tx
            .send(Ok(Bytes::from_static(
                b"event: ready\ndata: {\"status\":\"connected\"}\n\n",
            )))
            .await
            .is_err()
        {
            return;
        }

        let poll_interval = Duration::from_millis(KNOWLEDGE_SSE_POLL_INTERVAL_MS);
        let keepalive_interval = Duration::from_secs(KNOWLEDGE_SSE_KEEPALIVE_SECS);
        let mut last_activity = tokio::time::Instant::now();

        loop {
            if tx.is_closed() {
                break;
            }

            let mut drained_full_batch = false;
            if let Some(pool) = app.redis_pool.clone() {
                let key = stream_key.clone();
                let cursor = last_id.clone();
                let poll_res = tokio::task::spawn_blocking(move || {
                    pool.xrange_raw(&key, cursor.as_deref(), 50)
                })
                .await;

                if let Ok(Ok(events)) = poll_res {
                    drained_full_batch = events.len() >= 50;
                    for (id, fields) in events {
                        last_id = Some(id.clone());
                        let frame = format_knowledge_sse_event(&id, &fields);
                        if tx.send(Ok(Bytes::from(frame))).await.is_err() {
                            return;
                        }
                        last_activity = tokio::time::Instant::now();
                    }
                }
            }

            if drained_full_batch {
                continue;
            }

            if last_activity.elapsed() >= keepalive_interval {
                if tx
                    .send(Ok(Bytes::from_static(b": keepalive\n\n")))
                    .await
                    .is_err()
                {
                    return;
                }
                last_activity = tokio::time::Instant::now();
            }

            tokio::time::sleep(poll_interval).await;
        }
    });

    sse_response_from_rx(rx)
}

fn format_knowledge_sse_event(id: &str, fields: &[(String, String)]) -> String {
    let event_name = fields
        .iter()
        .find(|(k, _)| k == "event")
        .map(|(_, v)| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("document_status");
    let data = if let Some((_, raw_data)) = fields.iter().find(|(k, _)| k == "data") {
        raw_data.clone()
    } else {
        let mut map = serde_json::Map::new();
        for (k, v) in fields {
            if k != "event" {
                map.insert(k.clone(), serde_json::Value::String(v.clone()));
            }
        }
        serde_json::Value::Object(map).to_string()
    };
    format!("id: {id}\nevent: {event_name}\ndata: {data}\n\n")
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|idx| idx + 4)
}

async fn pump_chunked_sse(
    mut raw_rx: tokio::sync::mpsc::Receiver<Bytes>,
    mut buf: Vec<u8>,
    tx: tokio::sync::mpsc::Sender<Result<Bytes, io::Error>>,
) {
    loop {
        let line_end = loop {
            if let Some(pos) = buf.windows(2).position(|w| w == b"\r\n") {
                break Some(pos);
            }
            match raw_rx.recv().await {
                Some(chunk) => {
                    buf.extend_from_slice(&chunk);
                    if buf.len() > MAX_BRIDGE_HEADER_BYTES {
                        break None;
                    }
                }
                None => break None,
            }
        };
        let Some(line_end) = line_end else {
            break;
        };

        let size_line = String::from_utf8_lossy(&buf[..line_end]);
        let hex = size_line.trim().split(';').next().unwrap_or("").trim();
        let Ok(chunk_len) = usize::from_str_radix(hex, 16) else {
            break;
        };
        buf.drain(..line_end + 2);
        if chunk_len == 0 {
            break;
        }

        let needed = chunk_len + 2;
        while buf.len() < needed {
            match raw_rx.recv().await {
                Some(chunk) => buf.extend_from_slice(&chunk),
                None => break,
            }
        }

        let available = buf.len().min(chunk_len);
        if available > 0 {
            let payload = Bytes::copy_from_slice(&buf[..available]);
            if tx.send(Ok(payload)).await.is_err() {
                // Client disconnected; dropping `raw_rx` closes the channel so
                // `ChannelWriter::write` returns BrokenPipe and stops early.
                return;
            }
        }
        let drain_len = buf.len().min(needed);
        buf.drain(..drain_len);
        if available < chunk_len {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_writer_streams_and_detects_disconnect() {
        let (tx, mut rx) = tokio::sync::mpsc::channel::<Bytes>(4);
        let mut writer = ChannelWriter { tx };
        write_http_chunk(&mut writer, "data: hi\n\n").unwrap();
        let mut received = Vec::new();
        while let Ok(chunk) = rx.try_recv() {
            received.extend_from_slice(&chunk);
        }
        assert_eq!(received, b"a\r\ndata: hi\n\n\r\n");

        drop(rx);
        let err = writer.write(b"more").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
    }

    #[test]
    fn format_knowledge_sse_event_handles_data_and_flat_fields() {
        let unified = format_knowledge_sse_event(
            "1-0",
            &[
                ("event".into(), "knowledge_ingest".into()),
                ("data".into(), r#"{"status":"ready"}"#.into()),
            ],
        );
        assert_eq!(
            unified,
            "id: 1-0\nevent: knowledge_ingest\ndata: {\"status\":\"ready\"}\n\n"
        );

        let flat = format_knowledge_sse_event(
            "2-0",
            &[
                ("event".into(), "knowledge_ingest".into()),
                ("doc_id".into(), "d1".into()),
                ("status".into(), "ready".into()),
            ],
        );
        assert!(flat.starts_with("id: 2-0\nevent: knowledge_ingest\ndata: {"));
        assert!(flat.contains("\"doc_id\":\"d1\""));
        assert!(flat.contains("\"status\":\"ready\""));
    }
}
