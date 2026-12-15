use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use gateway_server::build_default_app;
use gateway_server::config::GatewayConfig;
use gateway_server::http::HttpRequest;
use gateway_server::json::parse_json;
use gateway_server::mq::{
    CleanupOutcome, CleanupTask, InMemoryIdempotencyStore, MilvusClient, MinioClient,
    ResourceCleanupConsumer,
};
use gateway_server::prod_adapters::{
    decode_resp, HttpDependencyProbe, HttpMilvusClient, HttpMinioClient, RespValue,
    TcpRedisStreamBackend,
};
use gateway_server::streams::{EventKind, EventStreamHub, RedisStreamBackend, StreamId};

// ============================================================================
// Loopback Mock Redis Server (RESP2: AUTH, PING, XADD, XREAD, XTRIM)
// ============================================================================

struct MockRedisState {
    expected_password: Option<String>,
    seq: AtomicU64,
    streams: Mutex<BTreeMap<String, Vec<(String, Vec<(String, String)>)>>>,
}

fn spawn_mock_redis(expected_password: Option<&str>) -> (String, Arc<AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock redis");
    listener
        .set_nonblocking(true)
        .expect("set nonblocking on mock redis");
    let addr = listener.local_addr().unwrap().to_string();
    let running = Arc::new(AtomicBool::new(true));
    let running_clone = running.clone();
    let state = Arc::new(MockRedisState {
        expected_password: expected_password.map(|s| s.to_string()),
        seq: AtomicU64::new(0),
        streams: Mutex::new(BTreeMap::new()),
    });

    thread::spawn(move || {
        while running_clone.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let st = state.clone();
                    thread::spawn(move || {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                        let mut reader = BufReader::new(stream.try_clone().unwrap());
                        let mut authed = st.expected_password.is_none();

                        while let Ok(frame) = decode_resp(&mut reader) {
                            let args: Vec<String> = match frame {
                                RespValue::Array(items) => items
                                    .iter()
                                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                                    .collect(),
                                _ => break,
                            };
                            if args.is_empty() {
                                break;
                            }
                            let cmd = args[0].to_ascii_uppercase();
                            let reply = match cmd.as_str() {
                                "AUTH" => {
                                    let supplied = args.last().map(|s| s.as_str()).unwrap_or("");
                                    match st.expected_password.as_deref() {
                                        Some(exp) if exp == supplied => {
                                            authed = true;
                                            b"+OK\r\n".to_vec()
                                        }
                                        Some(_) => b"-WRONGPASS invalid password\r\n".to_vec(),
                                        None => b"+OK\r\n".to_vec(),
                                    }
                                }
                                _ if !authed => b"-NOAUTH Authentication required\r\n".to_vec(),
                                "PING" => b"+PONG\r\n".to_vec(),
                                "XADD" if args.len() >= 5 => {
                                    let key = args[1].clone();
                                    let seq = st.seq.fetch_add(1, Ordering::SeqCst);
                                    let entry_id = format!("1700000000000-{}", seq);
                                    let mut fields = Vec::new();
                                    let mut i = 3;
                                    while i + 1 < args.len() {
                                        fields.push((args[i].clone(), args[i + 1].clone()));
                                        i += 2;
                                    }
                                    st.streams
                                        .lock()
                                        .unwrap()
                                        .entry(key)
                                        .or_insert_with(Vec::new)
                                        .push((entry_id.clone(), fields));
                                    format!("${}\r\n{}\r\n", entry_id.len(), entry_id).into_bytes()
                                }
                                "XREAD" => handle_mock_xread(&st, &args),
                                "XTRIM" if args.len() >= 4 => {
                                    let key = &args[1];
                                    let max_len = args
                                        .last()
                                        .and_then(|s| s.parse::<usize>().ok())
                                        .unwrap_or(0);
                                    let mut guard = st.streams.lock().unwrap();
                                    let removed = if let Some(entries) = guard.get_mut(key) {
                                        if entries.len() > max_len {
                                            let drop_n = entries.len() - max_len;
                                            entries.drain(0..drop_n);
                                            drop_n
                                        } else {
                                            0
                                        }
                                    } else {
                                        0
                                    };
                                    format!(":{}\r\n", removed).into_bytes()
                                }
                                _ => b"-ERR unknown command\r\n".to_vec(),
                            };
                            if stream.write_all(&reply).is_err() {
                                break;
                            }
                            let _ = stream.flush();
                        }
                    });
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    (addr, running)
}

fn handle_mock_xread(state: &MockRedisState, args: &[String]) -> Vec<u8> {
    let mut count: usize = usize::MAX;
    let mut streams_idx = None;
    let mut i = 1;
    while i < args.len() {
        let up = args[i].to_ascii_uppercase();
        if up == "COUNT" && i + 1 < args.len() {
            count = args[i + 1].parse::<usize>().unwrap_or(usize::MAX);
            i += 2;
        } else if up == "STREAMS" {
            streams_idx = Some(i + 1);
            break;
        } else {
            i += 1;
        }
    }
    let start_idx = match streams_idx {
        Some(idx) if idx + 1 < args.len() => idx,
        _ => return b"-ERR syntax error\r\n".to_vec(),
    };
    let stream_key = &args[start_idx];
    let after_raw = &args[start_idx + 1];
    let after_id = StreamId::parse(after_raw).unwrap_or(StreamId { ms: 0, seq: 0 });

    let guard = state.streams.lock().unwrap();
    let entries = match guard.get(stream_key) {
        Some(v) => v,
        None => return b"*-1\r\n".to_vec(),
    };
    let mut matched = Vec::new();
    for (id_str, fields) in entries {
        if let Ok(parsed_id) = StreamId::parse(id_str) {
            let include = if after_raw == "0-0" {
                true
            } else {
                parsed_id > after_id
            };
            if include {
                matched.push((id_str.clone(), fields.clone()));
                if matched.len() >= count {
                    break;
                }
            }
        }
    }
    if matched.is_empty() {
        return b"*-1\r\n".to_vec();
    }

    let mut out = String::new();
    out.push_str("*1\r\n*2\r\n");
    out.push_str(&format!("${}\r\n{}\r\n", stream_key.len(), stream_key));
    out.push_str(&format!("*{}\r\n", matched.len()));
    for (id_str, fields) in matched {
        out.push_str("*2\r\n");
        out.push_str(&format!("${}\r\n{}\r\n", id_str.len(), id_str));
        out.push_str(&format!("*{}\r\n", fields.len() * 2));
        for (k, v) in fields {
            out.push_str(&format!("${}\r\n{}\r\n", k.len(), k));
            out.push_str(&format!("${}\r\n{}\r\n", v.len(), v));
        }
    }
    out.into_bytes()
}

// ============================================================================
// Loopback Mock PostgreSQL, RabbitMQ, and HTTP Servers
// ============================================================================

fn spawn_mock_postgres(healthy: Arc<AtomicBool>) -> (String, Arc<AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock postgres");
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let running = Arc::new(AtomicBool::new(true));
    let running_clone = running.clone();

    thread::spawn(move || {
        while running_clone.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let ok = healthy.load(Ordering::Relaxed);
                    thread::spawn(move || {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = [0u8; 8];
                        if stream.read_exact(&mut buf).is_ok() {
                            if ok && buf == [0x00, 0x00, 0x00, 0x08, 0x04, 0xd2, 0x16, 0x2f] {
                                let _ = stream.write_all(b"N");
                            } else {
                                let _ = stream.write_all(b"E");
                            }
                            let _ = stream.flush();
                        }
                    });
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    (addr, running)
}

fn spawn_mock_tcp_accept_server() -> (String, Arc<AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock tcp");
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let running = Arc::new(AtomicBool::new(true));
    let running_clone = running.clone();

    thread::spawn(move || {
        while running_clone.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((_stream, _)) => {}
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    (addr, running)
}

#[derive(Debug, Clone)]
struct RecordedHttpRequest {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: String,
}

fn spawn_mock_http_server<F>(handler: F) -> (String, Arc<AtomicBool>, Arc<Mutex<Vec<RecordedHttpRequest>>>)
where
    F: Fn(&RecordedHttpRequest) -> (u16, String) + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock http");
    listener.set_nonblocking(true).unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let running = Arc::new(AtomicBool::new(true));
    let running_clone = running.clone();
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded_clone = recorded.clone();
    let handler_arc = Arc::new(handler);

    thread::spawn(move || {
        while running_clone.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let rec = recorded_clone.clone();
                    let h = handler_arc.clone();
                    thread::spawn(move || {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut reader = BufReader::new(stream.try_clone().unwrap());
                        let mut req_line = String::new();
                        if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
                            return;
                        }
                        let parts: Vec<&str> = req_line.split_whitespace().collect();
                        if parts.len() < 2 {
                            return;
                        }
                        let mut headers = BTreeMap::new();
                        let mut content_len = 0usize;
                        loop {
                            let mut line = String::new();
                            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                                break;
                            }
                            let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
                            if trimmed.is_empty() {
                                break;
                            }
                            if let Some((k, v)) = trimmed.split_once(':') {
                                let k_lc = k.trim().to_ascii_lowercase();
                                let v_s = v.trim().to_string();
                                if k_lc == "content-length" {
                                    content_len = v_s.parse().unwrap_or(0);
                                }
                                headers.insert(k_lc, v_s);
                            }
                        }
                        let mut body_bytes = vec![0u8; content_len];
                        if content_len > 0 {
                            let _ = reader.read_exact(&mut body_bytes);
                        }
                        let req = RecordedHttpRequest {
                            method: parts[0].to_string(),
                            path: parts[1].to_string(),
                            headers,
                            body: String::from_utf8_lossy(&body_bytes).to_string(),
                        };
                        let (status, resp_body) = h(&req);
                        rec.lock().unwrap().push(req);
                        let raw = format!(
                            "HTTP/1.1 {} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            status,
                            resp_body.len(),
                            resp_body
                        );
                        let _ = stream.write_all(raw.as_bytes());
                        let _ = stream.flush();
                    });
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    (addr, running, recorded)
}

// ============================================================================
// Integration Tests
// ============================================================================

#[tokio::test]
async fn resp2_auth_ping_xadd_xread_and_last_event_id_resume() {
    let (redis_addr, stop_redis) = spawn_mock_redis(Some("prod-pass-123"));

    // 1. Wrong password must fail AUTH
    let bad_client = TcpRedisStreamBackend::from_url(&format!("redis://:wrong@{}", redis_addr))
        .unwrap()
        .with_timeout(Duration::from_secs(2));
    let auth_err = bad_client.ping().await.unwrap_err();
    assert!(auth_err.contains("WRONGPASS"), "unexpected err: {}", auth_err);

    // 2. Valid password: PING succeeds
    let client = Arc::new(
        TcpRedisStreamBackend::from_url(&format!("redis://:prod-pass-123@{}", redis_addr))
            .unwrap()
            .with_timeout(Duration::from_secs(2)),
    );
    client.ping().await.expect("redis PING should succeed");

    // 3. XADD via EventStreamHub + XREAD resume with Last-Event-ID
    let hub = EventStreamHub::new(client.clone(), 100);
    let e1 = hub
        .publish_chat_delta("conv_42", r#"{"delta":"hello"}"#.to_string())
        .await
        .unwrap();
    let e2 = hub
        .publish_chat_delta("conv_42", r#"{"delta":" world"}"#.to_string())
        .await
        .unwrap();
    let e3 = hub
        .publish_compliance_violation("conv_42", r#"{"status":"blocked"}"#.to_string())
        .await
        .unwrap();

    let stream_key = EventStreamHub::chat_stream_key("conv_42");
    let all = client.xread(&stream_key, None, 10).await.unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].id, e1.id);
    assert_eq!(all[2].event, EventKind::ComplianceViolation);

    // Resume strictly after e1
    let resumed = hub
        .replay_from(&stream_key, Some(&e1.id.to_string()), 10)
        .await
        .unwrap();
    assert_eq!(resumed.len(), 2);
    assert_eq!(resumed[0].id, e2.id);
    assert_eq!(resumed[1].id, e3.id);

    // SSE format resume strictly after e2
    let sse = hub
        .replay_as_sse(&stream_key, Some(&e2.id.to_string()), 10)
        .await
        .unwrap();
    assert!(sse.contains(&format!("id: {}\n", e3.id)));
    assert!(sse.contains("event: compliance_violation\n"));

    // Caught up after e3 => empty replay
    let empty = hub
        .replay_from(&stream_key, Some(&e3.id.to_string()), 10)
        .await
        .unwrap();
    assert!(empty.is_empty());

    // XTRIM keeps at most 2 newest entries
    let trimmed = client.xtrim(&stream_key, 2).await.unwrap();
    assert_eq!(trimmed, 1);

    stop_redis.store(false, Ordering::Relaxed);
}

#[tokio::test]
async fn http_dependency_probe_all_green_200_and_single_point_failure_503() {
    let pg_ok = Arc::new(AtomicBool::new(true));
    let minio_ok = Arc::new(AtomicBool::new(true));
    let milvus_ok = Arc::new(AtomicBool::new(true));

    let (pg_addr, stop_pg) = spawn_mock_postgres(pg_ok.clone());
    let (redis_addr, stop_redis) = spawn_mock_redis(Some("probe-pass"));
    let (rmq_addr, stop_rmq) = spawn_mock_tcp_accept_server();

    let minio_flag = minio_ok.clone();
    let (minio_ep, stop_minio, _) = spawn_mock_http_server(move |req| {
        if req.method == "GET" && req.path == "/minio/health/live" {
            if minio_flag.load(Ordering::Relaxed) {
                (200, "ok".to_string())
            } else {
                (503, "storage offline".to_string())
            }
        } else {
            (404, "not found".to_string())
        }
    });

    let milvus_flag = milvus_ok.clone();
    let (milvus_ep, stop_milvus, _) = spawn_mock_http_server(move |req| {
        if req.method == "GET" && req.path == "/healthz" {
            if milvus_flag.load(Ordering::Relaxed) {
                (200, "OK".to_string())
            } else {
                (500, "index node down".to_string())
            }
        } else {
            (404, "not found".to_string())
        }
    });

    let mut cfg = GatewayConfig::for_test();
    cfg.postgres_addr = Some(pg_addr);
    cfg.redis_url = Some(format!("redis://:probe-pass@{}", redis_addr));
    cfg.minio_endpoint = Some(minio_ep);
    cfg.milvus_endpoint = Some(milvus_ep);
    cfg.rabbitmq_addr = Some(rmq_addr);

    let app = build_default_app(cfg).await;

    // 1. All 5 dependencies healthy => HTTP 200
    let ok_resp = app
        .handle_request(&HttpRequest::new("GET", "/health/ready"))
        .await;
    assert_eq!(ok_resp.status, 200, "body: {}", ok_resp.body);
    let ok_json = parse_json(&ok_resp.body).unwrap();
    assert_eq!(ok_json.get_str("status"), Some("ok"));
    let checks = ok_json.get("checks").unwrap();
    assert_eq!(checks.get_str("postgres"), Some("ok"));
    assert_eq!(checks.get_str("redis"), Some("ok"));
    assert_eq!(checks.get_str("minio"), Some("ok"));
    assert_eq!(checks.get_str("milvus"), Some("ok"));
    assert_eq!(checks.get_str("rabbitmq"), Some("ok"));

    // 2. Single-point failure: MinIO 503 => /health/ready returns 503 degraded
    minio_ok.store(false, Ordering::Relaxed);
    let deg_minio = app
        .handle_request(&HttpRequest::new("GET", "/health/ready"))
        .await;
    assert_eq!(deg_minio.status, 503);
    let deg_json = parse_json(&deg_minio.body).unwrap();
    assert_eq!(deg_json.get_str("status"), Some("degraded"));
    let c2 = deg_json.get("checks").unwrap();
    assert_eq!(c2.get_str("postgres"), Some("ok"));
    assert_eq!(c2.get_str("redis"), Some("ok"));
    assert!(c2.get_str("minio").unwrap().contains("503"));
    assert_eq!(c2.get_str("milvus"), Some("ok"));
    assert_eq!(c2.get_str("rabbitmq"), Some("ok"));

    // 3. Restore MinIO, fail Milvus => /health/ready returns 503 degraded
    minio_ok.store(true, Ordering::Relaxed);
    milvus_ok.store(false, Ordering::Relaxed);
    let deg_milvus = app
        .handle_request(&HttpRequest::new("GET", "/health/ready"))
        .await;
    assert_eq!(deg_milvus.status, 503);
    let deg_m_json = parse_json(&deg_milvus.body).unwrap();
    assert!(deg_m_json
        .get("checks")
        .unwrap()
        .get_str("milvus")
        .unwrap()
        .contains("500"));

    // 4. Direct HttpDependencyProbe check when RabbitMQ port is unreachable
    let dead_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_port_addr = dead_listener.local_addr().unwrap().to_string();
    drop(dead_listener);
    let probe = HttpDependencyProbe::new(None, None, None, None, Some(dead_port_addr))
        .with_timeout(Duration::from_millis(500));
    let report = probe.check_all().await;
    assert!(!report.is_all_ok());
    assert!(report.rabbitmq.is_err());

    stop_pg.store(false, Ordering::Relaxed);
    stop_redis.store(false, Ordering::Relaxed);
    stop_rmq.store(false, Ordering::Relaxed);
    stop_minio.store(false, Ordering::Relaxed);
    stop_milvus.store(false, Ordering::Relaxed);
}

#[tokio::test]
async fn http_minio_and_milvus_cleanup_requests_and_idempotency() {
    let (minio_ep, stop_minio, minio_reqs) = spawn_mock_http_server(|req| {
        if req.method == "GET" && req.path == "/minio/health/live" {
            (200, "ok".to_string())
        } else if req.method == "DELETE" && req.path == "/docs/tenant/missing.pdf" {
            (404, "NoSuchKey".to_string())
        } else if req.method == "DELETE" && req.path.starts_with("/docs/") {
            (204, String::new())
        } else {
            (400, "bad request".to_string())
        }
    });

    let (milvus_ep, stop_milvus, milvus_reqs) = spawn_mock_http_server(|req| {
        if req.method == "GET" && req.path == "/healthz" {
            (200, "OK".to_string())
        } else if req.method == "POST" && req.path == "/v2/vectordb/entities/delete" {
            (200, r#"{"code":0,"data":{"deleteCount":2}}"#.to_string())
        } else {
            (404, "not found".to_string())
        }
    });

    let minio = Arc::new(
        HttpMinioClient::new(&minio_ep)
            .with_credentials(Some("ak-test".to_string()), None)
            .with_timeout(Duration::from_secs(2)),
    );
    let milvus = Arc::new(
        HttpMilvusClient::new(&milvus_ep)
            .with_token(Some("milvus-token".to_string()))
            .with_timeout(Duration::from_secs(2)),
    );
    minio.health_check().await.unwrap();
    milvus.health_check().await.unwrap();

    let idempotency = Arc::new(InMemoryIdempotencyStore::new());
    let consumer = ResourceCleanupConsumer::new(milvus.clone(), minio.clone(), idempotency);

    let task = CleanupTask {
        event_id: "evt_cleanup_001".to_string(),
        resource_type: "document".to_string(),
        milvus_collection: Some("kb_chunks".to_string()),
        milvus_ids: vec!["vec_1".to_string(), "vec_2".to_string()],
        minio_bucket: Some("docs".to_string()),
        minio_keys: vec![
            "tenant/a.pdf".to_string(),
            "tenant/missing.pdf".to_string(),
            "tenant/b.pdf".to_string(),
        ],
    };

    let outcome = consumer
        .handle_task(&task)
        .await
        .expect("cleanup should succeed");
    assert_eq!(
        outcome,
        CleanupOutcome::Executed {
            milvus_deleted: 2,
            minio_deleted: 2,
        }
    );

    // Duplicate delivery must be skipped without issuing new HTTP requests
    let dup = consumer.handle_task(&task).await.expect("idempotent skip");
    assert_eq!(dup, CleanupOutcome::DuplicateSkipped);

    // Verify MinIO HTTP DELETE calls
    let m_reqs = minio_reqs.lock().unwrap();
    let delete_paths: Vec<String> = m_reqs
        .iter()
        .filter(|r| r.method == "DELETE")
        .map(|r| r.path.clone())
        .collect();
    assert_eq!(
        delete_paths,
        vec![
            "/docs/tenant/a.pdf".to_string(),
            "/docs/tenant/missing.pdf".to_string(),
            "/docs/tenant/b.pdf".to_string(),
        ]
    );

    // Verify Milvus HTTP POST delete call
    let v_reqs = milvus_reqs.lock().unwrap();
    let post_req = v_reqs
        .iter()
        .find(|r| r.method == "POST" && r.path == "/v2/vectordb/entities/delete")
        .expect("milvus delete POST recorded");
    assert_eq!(
        post_req.headers.get("authorization").map(|s| s.as_str()),
        Some("Bearer milvus-token")
    );
    let body_json = parse_json(&post_req.body).unwrap();
    assert_eq!(body_json.get_str("collectionName"), Some("kb_chunks"));
    assert_eq!(
        body_json.get_str("filter"),
        Some(r#"id in ["vec_1","vec_2"]"#)
    );

    stop_minio.store(false, Ordering::Relaxed);
    stop_milvus.store(false, Ordering::Relaxed);
}
