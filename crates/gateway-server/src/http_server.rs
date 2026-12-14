//! Async HTTP server built on `axum 0.8` + `tokio`, with graceful shutdown,
//! direct SSE frame streaming for live chat turns, and blocking Redis `XREAD BLOCK`
//! long-lived SSE streaming for `/api/knowledge/events`, `/api/chat/events`, and `/api/streams/{topic}`.

use std::io::{self, BufRead};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body, Bytes};
use axum::extract::{Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Router;
use futures_util::{stream, Stream, StreamExt};

use crate::auth::Role;
use crate::conversations::ConversationError;
use crate::http::GatewayApp;
use crate::http_aligned::extract_query_param;
use crate::http_wire::{HttpRequest, HttpResponse};
use crate::infra::redis_pool::RedisPool;
use crate::json::parse_json;
use crate::streams::EventStreamHub;

const MAX_HTTP_BODY_BYTES: usize = 16 * 1024 * 1024;
const SSE_CHANNEL_CAPACITY: usize = 32;
const SSE_BLOCK_MS: usize = 15_000;
const SSE_KEEPALIVE_SECS: u64 = 15;
const SSE_REPLAY_BATCH_LIMIT: usize = 200;
const SSE_XREAD_COUNT: usize = 50;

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
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) -> io::Result<()> {
    let listen_addr = app.config.gateway_listen_addr.clone();
    let listener = tokio::net::TcpListener::bind(&listen_addr).await?;
    let router = Router::new()
        .fallback(handle_axum_request)
        .with_state(app);

    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            if *shutdown.borrow() {
                return;
            }
            while shutdown.changed().await.is_ok() {
                if *shutdown.borrow() {
                    break;
                }
            }
        })
        .await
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
    if http_req.method == "GET" {
        if clean_path == "/api/knowledge/events" {
            return stream_knowledge_events(app, http_req).await;
        }
        if clean_path == "/api/chat/events" {
            return stream_chat_events(app, http_req).await;
        }
        if let Some(topic) = clean_path.strip_prefix("/api/streams/") {
            if !topic.is_empty() && app.redis_pool.is_some() {
                let topic_owned = topic.to_string();
                return stream_topic_events(app, http_req, topic_owned).await;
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

fn sse_response_from_stream<S>(body_stream: S) -> Response
where
    S: Stream<Item = Result<Bytes, io::Error>> + Send + 'static,
{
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

fn sse_response_from_rx(rx: tokio::sync::mpsc::Receiver<Result<Bytes, io::Error>>) -> Response {
    let body_stream = stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    });
    sse_response_from_stream(body_stream)
}

/// Streams pure SSE frames directly from `GatewayApp::handle_stream_message_live` into an
/// async `axum::body::Body` stream without manual HTTP/1.1 or chunked framing.
async fn stream_live_chat(app: Arc<GatewayApp>, http_req: HttpRequest, conv_id: String) -> Response {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Result<Bytes, io::Error>>(SSE_CHANNEL_CAPACITY);
    let handle = tokio::spawn(async move {
        app.handle_stream_message_live(&http_req, &conv_id, tx).await
    });

    // Wait for the first SSE frame (confirms pre-stream auth/validation passed) or channel close.
    let Some(first_frame) = rx.recv().await else {
        return match handle.await {
            Ok(Err(resp)) => to_axum_response(resp),
            Ok(Ok(())) => to_axum_response(HttpResponse::error(
                500,
                "INTERNAL_ERROR",
                "gateway stream ended before sending SSE frames",
            )),
            Err(_) => to_axum_response(HttpResponse::error(
                500,
                "INTERNAL_ERROR",
                "gateway stream task panicked",
            )),
        };
    };

    drop(handle);
    let body_stream = stream::once(async move { first_frame }).chain(stream::unfold(
        rx,
        |mut rx| async move { rx.recv().await.map(|item| (item, rx)) },
    ));
    sse_response_from_stream(body_stream)
}

/// True live SSE streaming for `POST /api/chat/resume` (emits `approval_resolved` frame
/// then streams continuation tokens incrementally via `handle_stream_message_live`).
async fn stream_live_chat_resume(app: Arc<GatewayApp>, http_req: HttpRequest) -> Response {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Result<Bytes, io::Error>>(SSE_CHANNEL_CAPACITY);
    let handle = tokio::spawn(async move {
        app.handle_chat_resume_live(&http_req, tx).await
    });

    let Some(first_frame) = rx.recv().await else {
        return match handle.await {
            Ok(Err(resp)) => to_axum_response(resp),
            Ok(Ok(())) => to_axum_response(HttpResponse::error(
                500,
                "INTERNAL_ERROR",
                "resume stream ended before sending SSE frames",
            )),
            Err(_) => to_axum_response(HttpResponse::error(
                500,
                "INTERNAL_ERROR",
                "resume stream task panicked",
            )),
        };
    };

    drop(handle);
    let body_stream = stream::once(async move { first_frame }).chain(stream::unfold(
        rx,
        |mut rx| async move { rx.recv().await.map(|item| (item, rx)) },
    ));
    sse_response_from_stream(body_stream)
}

fn extract_last_event_id(req: &HttpRequest) -> Option<String> {
    req.header("last-event-id")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Generic long-lived SSE subscription backed by Redis `XREAD BLOCK` (15s blocking wait +
/// keepalive heartbeat on timeout, zero polling).
fn stream_redis_sse(
    redis_pool: Option<RedisPool>,
    stream_key: String,
    after_id: Option<String>,
    default_event_name: &'static str,
) -> Response {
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

        let Some(pool) = redis_pool else {
            let keepalive = Duration::from_secs(SSE_KEEPALIVE_SECS);
            loop {
                tokio::select! {
                    _ = tx.closed() => break,
                    _ = tokio::time::sleep(keepalive) => {
                        if tx
                            .send(Ok(Bytes::from_static(b": keepalive\n\n")))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            }
            return;
        };

        let mut cursor = if let Some(last_id) = after_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            let mut next_cursor = last_id.clone();
            let replay_res = tokio::select! {
                _ = tx.closed() => return,
                res = pool.xrange_raw(&stream_key, Some(&last_id), SSE_REPLAY_BATCH_LIMIT) => res,
            };
            if let Ok(events) = replay_res {
                for (id, fields) in events {
                    next_cursor = id.clone();
                    let frame = format_sse_stream_event(&id, &fields, default_event_name);
                    if tx.send(Ok(Bytes::from(frame))).await.is_err() {
                        return;
                    }
                }
            }
            next_cursor
        } else {
            "$".to_string()
        };

        let mut dedicated_conn: Option<redis::aio::MultiplexedConnection> = None;
        loop {
            if tx.is_closed() {
                break;
            }
            if dedicated_conn.is_none() {
                let open_res = tokio::select! {
                    _ = tx.closed() => break,
                    res = pool.open_dedicated_stream_conn() => res,
                };
                match open_res {
                    Ok(conn) => dedicated_conn = Some(conn),
                    Err(err) => {
                        eprintln!("[sse] dedicated redis connect error stream={} err={}", stream_key, err);
                        tokio::select! {
                            _ = tx.closed() => break,
                            _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                        }
                        if tx.send(Ok(Bytes::from_static(b": keepalive\n\n"))).await.is_err() {
                            return;
                        }
                        continue;
                    }
                }
            }
            let Some(conn) = dedicated_conn.as_mut() else {
                continue;
            };
            let read_res = tokio::select! {
                _ = tx.closed() => break,
                res = RedisPool::xread_block_on_conn(conn, &stream_key, &cursor, SSE_BLOCK_MS, SSE_XREAD_COUNT) => res,
            };

            match read_res {
                Ok(events) if !events.is_empty() => {
                    for (id, fields) in events {
                        cursor = id.clone();
                        let frame = format_sse_stream_event(&id, &fields, default_event_name);
                        if tx.send(Ok(Bytes::from(frame))).await.is_err() {
                            return;
                        }
                    }
                }
                Ok(_) => {
                    if tx.send(Ok(Bytes::from_static(b": keepalive\n\n"))).await.is_err() {
                        return;
                    }
                }
                Err(err) => {
                    eprintln!("[sse] dedicated xread_block error stream={} err={}", stream_key, err);
                    dedicated_conn = None;
                    tokio::select! {
                        _ = tx.closed() => break,
                        _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                    }
                    if tx.send(Ok(Bytes::from_static(b": keepalive\n\n"))).await.is_err() {
                        return;
                    }
                }
            }
        }
    });

    sse_response_from_rx(rx)
}

async fn verify_conv_access(
    app: &GatewayApp,
    conv_id: &str,
    user_id: &str,
    is_admin: bool,
) -> Result<(), HttpResponse> {
    app.conversations
        .get_conversation_for_user(conv_id, user_id, is_admin)
        .await
        .map(|_| ())
        .map_err(|e| {
            let code = if matches!(e, ConversationError::Forbidden) {
                403
            } else {
                404
            };
            HttpResponse::error(code, "CONVERSATION_ACCESS_ERROR", &e.to_string())
        })
}

async fn stream_knowledge_events(app: Arc<GatewayApp>, http_req: HttpRequest) -> Response {
    let principal = match app.authenticate(&http_req).await {
        Ok(p) => p,
        Err(resp) => return to_axum_response(resp),
    };
    stream_redis_sse(
        app.redis_pool.clone(),
        format!("stream:knowledge:{}", principal.user_id),
        extract_last_event_id(&http_req),
        "document_status",
    )
}

async fn stream_chat_events(app: Arc<GatewayApp>, http_req: HttpRequest) -> Response {
    let principal = match app.authenticate(&http_req).await {
        Ok(p) => p,
        Err(resp) => return to_axum_response(resp),
    };
    let conv_id = extract_query_param(&http_req.path, "thread_id")
        .or_else(|| extract_query_param(&http_req.path, "conversation_id"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let stream_key = if let Some(cid) = conv_id {
        if let Err(resp) =
            verify_conv_access(&app, &cid, &principal.user_id, principal.role == Role::Admin).await
        {
            return to_axum_response(resp);
        }
        EventStreamHub::chat_stream_key(&cid)
    } else {
        format!("stream:chat:user:{}", principal.user_id)
    };
    stream_redis_sse(
        app.redis_pool.clone(),
        stream_key,
        extract_last_event_id(&http_req),
        "chat_event",
    )
}

async fn stream_topic_events(
    app: Arc<GatewayApp>,
    http_req: HttpRequest,
    topic: String,
) -> Response {
    let (stream_key, default_event) = match topic.as_str() {
        "updates" => (
            EventStreamHub::STREAM_SYSTEM_UPDATES.to_string(),
            "android_release",
        ),
        "config" => {
            if let Err(resp) = app.authenticate(&http_req).await {
                return to_axum_response(resp);
            }
            (
                EventStreamHub::STREAM_CONFIG_REFRESH.to_string(),
                "config_refresh",
            )
        }
        conv_id => {
            let principal = match app.authenticate(&http_req).await {
                Ok(p) => p,
                Err(resp) => return to_axum_response(resp),
            };
            if let Err(resp) = verify_conv_access(
                &app,
                conv_id,
                &principal.user_id,
                principal.role == Role::Admin,
            )
            .await
            {
                return to_axum_response(resp);
            }
            (EventStreamHub::chat_stream_key(conv_id), "chat_event")
        }
    };
    stream_redis_sse(
        app.redis_pool.clone(),
        stream_key,
        extract_last_event_id(&http_req),
        default_event,
    )
}

fn format_sse_stream_event(
    id: &str,
    fields: &[(String, String)],
    default_event_name: &str,
) -> String {
    let event_name = fields
        .iter()
        .find(|(k, _)| k == "event")
        .map(|(_, v)| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(default_event_name);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn direct_sse_frame_channel_streams_and_detects_disconnect() {
        let (tx, mut rx) = tokio::sync::mpsc::channel::<Result<Bytes, io::Error>>(4);
        assert!(tx
            .send(Ok(Bytes::from_static(b"event: delta\ndata: hi\n\n")))
            .await
            .is_ok());
        let received = rx.try_recv().unwrap().unwrap();
        assert_eq!(received.as_ref(), b"event: delta\ndata: hi\n\n");

        drop(rx);
        assert!(tx
            .send(Ok(Bytes::from_static(b"event: delta\ndata: more\n\n")))
            .await
            .is_err());
    }

    #[test]
    fn format_sse_stream_event_handles_data_flat_and_default_event() {
        let unified = format_sse_stream_event(
            "1-0",
            &[
                ("event".into(), "knowledge_ingest".into()),
                ("data".into(), r#"{"status":"ready"}"#.into()),
            ],
            "document_status",
        );
        assert_eq!(
            unified,
            "id: 1-0\nevent: knowledge_ingest\ndata: {\"status\":\"ready\"}\n\n"
        );

        let flat = format_sse_stream_event(
            "2-0",
            &[
                ("doc_id".into(), "d1".into()),
                ("status".into(), "ready".into()),
            ],
            "document_status",
        );
        assert!(flat.starts_with("id: 2-0\nevent: document_status\ndata: {"));
        assert!(flat.contains("\"doc_id\":\"d1\""));
        assert!(flat.contains("\"status\":\"ready\""));
    }
}
