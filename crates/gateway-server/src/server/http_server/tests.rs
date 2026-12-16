use super::*;
use axum::body::Bytes;
use futures_util::StreamExt;
use sse::{format_sse_stream_event, stream_redis_sse};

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

#[tokio::test]
async fn stream_redis_sse_terminates_immediately_on_shutdown() {
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let resp = stream_redis_sse(None, "stream:test".into(), None, "chat_event", shutdown_rx);
    let mut body = resp.into_body().into_data_stream();

    let first = tokio::time::timeout(Duration::from_secs(1), body.next())
        .await
        .expect("ready frame should arrive immediately")
        .expect("stream should yield ready frame")
        .expect("ready frame should be ok");
    assert!(std::str::from_utf8(&first)
        .unwrap_or("")
        .contains("event: ready"));

    let _ = shutdown_tx.send(true);
    let next = tokio::time::timeout(Duration::from_secs(1), body.next())
        .await
        .expect("SSE stream must close promptly on shutdown");
    assert!(next.is_none());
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
