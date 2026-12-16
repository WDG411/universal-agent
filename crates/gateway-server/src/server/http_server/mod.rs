//! Async HTTP server built on `axum 0.8` + `tokio`, with bounded graceful shutdown,
//! direct SSE frame streaming for live chat turns, and shutdown-aware Redis `XREAD BLOCK`
//! long-lived SSE streaming for `/api/knowledge/events`, `/api/chat/events`, and `/api/streams/{topic}`.

mod sse;

use std::io::{self, BufRead};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Router;

use crate::http::GatewayApp;
use crate::http_wire::{HttpRequest, HttpResponse};
use crate::json::parse_json;

use sse::{
    stream_chat_events, stream_knowledge_events, stream_live_chat, stream_live_chat_resume,
    stream_topic_events,
};

const MAX_HTTP_BODY_BYTES: usize = 16 * 1024 * 1024;
/// Maximum time to wait for in-flight HTTP/SSE connections to drain after SIGTERM before
/// returning control to `main.rs` (so RabbitMQ workers can still drain well within systemd's 20s limit).
const HTTP_GRACEFUL_DRAIN_SECS: u64 = 6;

#[derive(Clone)]
struct HttpServerState {
    app: Arc<GatewayApp>,
    shutdown: tokio::sync::watch::Receiver<bool>,
}

pub(super) async fn wait_for_shutdown(shutdown: &mut tokio::sync::watch::Receiver<bool>) {
    if *shutdown.borrow() {
        return;
    }
    while shutdown.changed().await.is_ok() {
        if *shutdown.borrow() {
            break;
        }
    }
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

/// Native async Axum 0.8 HTTP server entry point with graceful shutdown.
pub async fn serve(app: Arc<GatewayApp>) -> io::Result<()> {
    let (tx, rx) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        shutdown_signal().await;
        let _ = tx.send(true);
    });
    serve_with_shutdown(app, rx).await
}

/// Native async Axum 0.8 HTTP server sharing an external shutdown watch channel
/// (coordinated with main-runtime RabbitMQ background workers).
pub async fn serve_with_shutdown(
    app: Arc<GatewayApp>,
    shutdown: tokio::sync::watch::Receiver<bool>,
) -> io::Result<()> {
    let listen_addr = app.config.gateway_listen_addr.clone();
    let listener = tokio::net::TcpListener::bind(&listen_addr).await?;
    let state = HttpServerState {
        app,
        shutdown: shutdown.clone(),
    };
    let router = Router::new()
        .fallback(handle_axum_request)
        .with_state(state);

    let mut graceful_watch = shutdown.clone();
    let mut drain_watch = shutdown;
    let serve_fut = std::future::IntoFuture::into_future(
        axum::serve(listener, router).with_graceful_shutdown(async move {
            wait_for_shutdown(&mut graceful_watch).await;
        }),
    );
    tokio::pin!(serve_fut);

    tokio::select! {
        res = &mut serve_fut => res,
        _ = wait_for_shutdown(&mut drain_watch) => {
            match tokio::time::timeout(Duration::from_secs(HTTP_GRACEFUL_DRAIN_SECS), serve_fut).await {
                Ok(res) => res,
                Err(_) => {
                    eprintln!(
                        "[http] graceful drain timed out after {}s, forcing HTTP exit",
                        HTTP_GRACEFUL_DRAIN_SECS
                    );
                    Ok(())
                }
            }
        }
    }
}

pub async fn shutdown_signal() {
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
    tokio::select! { _ = ctrl_c => {}, _ = terminate => {} }
    eprintln!("[http] shutdown signal received, draining active connections");
}

async fn handle_axum_request(State(state): State<HttpServerState>, req: Request) -> Response {
    let app = state.app;
    let shutdown = state.shutdown;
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
    if http_req.method == "GET" {
        if clean_path == "/api/knowledge/events" {
            return stream_knowledge_events(app, http_req, shutdown).await;
        }
        if clean_path == "/api/chat/events" {
            return stream_chat_events(app, http_req, shutdown).await;
        }
        if let Some(topic) = clean_path.strip_prefix("/api/streams/") {
            if !topic.is_empty() && app.redis_pool.is_some() {
                let topic_owned = topic.to_string();
                return stream_topic_events(app, http_req, topic_owned, shutdown).await;
            }
        }
    }

    if http_req.method == "POST" && clean_path == "/api/chat/resume" {
        return stream_live_chat_resume(app, http_req).await;
    }

    if let Some(conv_id) = resolve_live_chat_stream_conv_id(&http_req) {
        return stream_live_chat(app, http_req, conv_id).await;
    }

    let log_method = http_req.method.clone();
    let log_path = http_req.path.clone();
    let resp = app.handle_request(&http_req).await;

    if log_path.starts_with("/api/auth/") || resp.status >= 500 {
        eprintln!("[http] {} {} -> {}", log_method, log_path, resp.status);
    }
    to_axum_response(resp)
}

pub(super) fn to_axum_response(resp: HttpResponse) -> Response {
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

#[cfg(test)]
mod tests;
