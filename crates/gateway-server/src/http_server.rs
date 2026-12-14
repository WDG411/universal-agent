//! Async HTTP server built on `axum 0.8` + `tokio`, with graceful shutdown
//! and a non-blocking loopback SSE streaming bridge for live chat turns.

use std::io::{self, BufRead, Write};
use std::net::TcpStream;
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
const HTTP_WRITE_TIMEOUT_SECS: u64 = 600;
const SSE_CHANNEL_CAPACITY: usize = 32;
const MAX_BRIDGE_HEADER_BYTES: usize = 64 * 1024;

pub(crate) fn write_http_chunk(stream: &mut TcpStream, data: &str) -> io::Result<()> {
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
        http_req.body = String::from_utf8_lossy(&body_bytes).into_owned();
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

/// Bridges `GatewayApp::handle_stream_message_live` (which writes HTTP/1.1 chunked SSE
/// into a blocking `std::net::TcpStream`) onto an async `axum::body::Body` stream via an
/// ephemeral loopback socket pair so Tokio worker threads are never blocked.
async fn stream_live_chat(app: Arc<GatewayApp>, http_req: HttpRequest, conv_id: String) -> Response {
    let pair_listener = match tokio::net::TcpListener::bind("127.0.0.1:0").await {
        Ok(l) => l,
        Err(err) => {
            eprintln!("[http] loopback bind failed for live SSE: {err}");
            return to_axum_response(HttpResponse::error(
                500,
                "INTERNAL_ERROR",
                "failed to initialize SSE stream bridge",
            ));
        }
    };
    let pair_addr = match pair_listener.local_addr() {
        Ok(addr) => addr,
        Err(err) => {
            eprintln!("[http] loopback local_addr failed: {err}");
            return to_axum_response(HttpResponse::error(
                500,
                "INTERNAL_ERROR",
                "failed to initialize SSE stream bridge",
            ));
        }
    };
    let pair_res = tokio::try_join!(
        async { pair_listener.accept().await.map(|(s, _)| s) },
        tokio::net::TcpStream::connect(pair_addr),
    );
    drop(pair_listener);

    let (reader_async, writer_async) = match pair_res {
        Ok(pair) => pair,
        Err(err) => {
            eprintln!("[http] loopback pair connect failed: {err}");
            return to_axum_response(HttpResponse::error(
                500,
                "INTERNAL_ERROR",
                "failed to connect SSE stream bridge",
            ));
        }
    };
    let _ = reader_async.set_nodelay(true);

    let mut writer_std = match writer_async.into_std() {
        Ok(s) => s,
        Err(err) => {
            eprintln!("[http] loopback into_std failed: {err}");
            return to_axum_response(HttpResponse::error(
                500,
                "INTERNAL_ERROR",
                "failed to prepare SSE writer socket",
            ));
        }
    };
    if let Err(err) = writer_std.set_nonblocking(false) {
        eprintln!("[http] loopback set_nonblocking(false) failed: {err}");
        return to_axum_response(HttpResponse::error(
            500,
            "INTERNAL_ERROR",
            "failed to configure SSE writer socket",
        ));
    }
    let _ = writer_std.set_nodelay(true);
    let _ = writer_std.set_write_timeout(Some(Duration::from_secs(HTTP_WRITE_TIMEOUT_SECS)));

    let handle = tokio::task::spawn_blocking(move || {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            app.handle_stream_message_live(&http_req, &conv_id, &mut writer_std)
        }))
    });

    // Wait for either the HTTP/1.1 SSE headers (stream started) or EOF (pre-stream error/panic).
    let mut buf = Vec::with_capacity(4096);
    let header_end = loop {
        if let Some(pos) = find_header_end(&buf) {
            break Some(pos);
        }
        match read_more(&reader_async, &mut buf).await {
            Ok(0) => break None,
            Ok(_) => {
                if buf.len() > MAX_BRIDGE_HEADER_BYTES {
                    break None;
                }
            }
            Err(_) => break None,
        }
    };

    let Some(body_start) = header_end else {
        drop(reader_async);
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

    // Strip the bridge's HTTP/1.1 response head and stream decoded SSE chunks to Axum.
    buf.drain(..body_start);
    drop(handle);

    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, io::Error>>(SSE_CHANNEL_CAPACITY);
    tokio::spawn(pump_chunked_sse(reader_async, buf, tx));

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

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|idx| idx + 4)
}

async fn read_more(stream: &tokio::net::TcpStream, buf: &mut Vec<u8>) -> io::Result<usize> {
    let mut tmp = [0u8; 8192];
    loop {
        stream.readable().await?;
        match stream.try_read(&mut tmp) {
            Ok(0) => return Ok(0),
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                return Ok(n);
            }
            Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => continue,
            Err(e) => return Err(e),
        }
    }
}

async fn pump_chunked_sse(
    reader: tokio::net::TcpStream,
    mut buf: Vec<u8>,
    tx: tokio::sync::mpsc::Sender<Result<Bytes, io::Error>>,
) {
    loop {
        let line_end = loop {
            if let Some(pos) = buf.windows(2).position(|w| w == b"\r\n") {
                break Some(pos);
            }
            match read_more(&reader, &mut buf).await {
                Ok(0) => break None,
                Ok(_) => {
                    if buf.len() > MAX_BRIDGE_HEADER_BYTES {
                        break None;
                    }
                }
                Err(_) => break None,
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
            match read_more(&reader, &mut buf).await {
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => return,
            }
        }

        let available = buf.len().min(chunk_len);
        if available > 0 {
            let payload = Bytes::copy_from_slice(&buf[..available]);
            if tx.send(Ok(payload)).await.is_err() {
                // Client disconnected; dropping `reader` closes the loopback socket so
                // `handle_stream_message_live` observes a write error and stops early.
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
