//! SSE streaming endpoints for `http_server` with shutdown-aware stream termination.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::Response;
use futures_util::{stream, Stream, StreamExt};

use crate::auth::Role;
use crate::conversations::ConversationError;
use crate::http::GatewayApp;
use crate::http_aligned::extract_query_param;
use crate::http_wire::{HttpRequest, HttpResponse};
use crate::infra::redis_pool::RedisPool;
use crate::streams::EventStreamHub;

use super::{to_axum_response, wait_for_shutdown};

const SSE_CHANNEL_CAPACITY: usize = 32;
const SSE_BLOCK_MS: usize = 15_000;
const SSE_KEEPALIVE_SECS: u64 = 15;
const SSE_REPLAY_BATCH_LIMIT: usize = 200;
const SSE_XREAD_COUNT: usize = 50;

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
pub(super) async fn stream_live_chat(
    app: Arc<GatewayApp>,
    http_req: HttpRequest,
    conv_id: String,
) -> Response {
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
pub(super) async fn stream_live_chat_resume(
    app: Arc<GatewayApp>,
    http_req: HttpRequest,
) -> Response {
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
/// keepalive heartbeat on timeout, zero polling). Terminates immediately when `shutdown` fires
/// so graceful server restarts never hang on open SSE clients.
pub(super) fn stream_redis_sse(
    redis_pool: Option<RedisPool>,
    stream_key: String,
    after_id: Option<String>,
    default_event_name: &'static str,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) -> Response {
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, io::Error>>(SSE_CHANNEL_CAPACITY);
    tokio::spawn(async move {
        if *shutdown.borrow() {
            return;
        }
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
                    _ = wait_for_shutdown(&mut shutdown) => break,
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
                _ = wait_for_shutdown(&mut shutdown) => return,
                res = pool.xrange_raw(&stream_key, Some(&last_id), SSE_REPLAY_BATCH_LIMIT) => res,
            };
            if let Ok(events) = replay_res {
                for (id, fields) in events {
                    if *shutdown.borrow() {
                        return;
                    }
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
            if tx.is_closed() || *shutdown.borrow() {
                break;
            }
            if dedicated_conn.is_none() {
                let open_res = tokio::select! {
                    _ = tx.closed() => break,
                    _ = wait_for_shutdown(&mut shutdown) => break,
                    res = pool.open_dedicated_stream_conn() => res,
                };
                match open_res {
                    Ok(conn) => dedicated_conn = Some(conn),
                    Err(err) => {
                        eprintln!("[sse] dedicated redis connect error stream={} err={}", stream_key, err);
                        tokio::select! {
                            _ = tx.closed() => break,
                            _ = wait_for_shutdown(&mut shutdown) => break,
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
                _ = wait_for_shutdown(&mut shutdown) => break,
                res = RedisPool::xread_block_on_conn(conn, &stream_key, &cursor, SSE_BLOCK_MS, SSE_XREAD_COUNT) => res,
            };

            match read_res {
                Ok(events) if !events.is_empty() => {
                    for (id, fields) in events {
                        if *shutdown.borrow() {
                            return;
                        }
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
                        _ = wait_for_shutdown(&mut shutdown) => break,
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

pub(super) async fn stream_knowledge_events(
    app: Arc<GatewayApp>,
    http_req: HttpRequest,
    shutdown: tokio::sync::watch::Receiver<bool>,
) -> Response {
    let principal = match app.authenticate(&http_req).await {
        Ok(p) => p,
        Err(resp) => return to_axum_response(resp),
    };
    stream_redis_sse(
        app.redis_pool.clone(),
        format!("stream:knowledge:{}", principal.user_id),
        extract_last_event_id(&http_req),
        "document_status",
        shutdown,
    )
}

pub(super) async fn stream_chat_events(
    app: Arc<GatewayApp>,
    http_req: HttpRequest,
    shutdown: tokio::sync::watch::Receiver<bool>,
) -> Response {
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
        shutdown,
    )
}

pub(super) async fn stream_topic_events(
    app: Arc<GatewayApp>,
    http_req: HttpRequest,
    topic: String,
    shutdown: tokio::sync::watch::Receiver<bool>,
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
        shutdown,
    )
}

pub(super) fn format_sse_stream_event(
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
