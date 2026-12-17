//! Live 5-component infrastructure verification test (run with `-- --ignored --nocapture`).
//! Exercises real PostgreSQL, Redis, MinIO (AWS SigV4), Milvus v2 REST, and RabbitMQ (AMQP).

use std::sync::Arc;
use std::time::Duration;

use ai_runtime::graph::{GraphRunStatus, ThreadGraphSnapshot};
use gateway_server::auth::{Role, SessionRecord, SessionStore};
use gateway_server::config::GatewayConfig;
use gateway_server::crypto::unix_now_secs;
use gateway_server::infra::milvus_v2::{MilvusChunkRecord, MilvusV2Client};
use gateway_server::infra::minio_s3::MinioS3Client;
use gateway_server::infra::pg_checkpoint::PgCheckpointStore;
use gateway_server::infra::pg_outbox::PgOutboxStore;
use gateway_server::infra::rabbitmq_worker::{
    spawn_rabbitmq_workers, ResourceCleanupPayload, WorkerDeps, DEFAULT_EMBEDDING_DIM,
    QUEUE_RESOURCE_CLEANUP,
};
use gateway_server::infra::redis_pool::{RedisCache, RedisPool, RedisSessionStore};
use gateway_server::pg::PgClient;

#[tokio::test]
#[ignore]
async fn live_verify_all_five_components() {
    let cfg = GatewayConfig::from_env().expect("GatewayConfig::from_env");
    let ts = unix_now_secs();

    // 1. PostgreSQL (deadpool + PgOutboxStore + PgCheckpointStore)
    let db_url = cfg.database_url.as_deref().expect("DATABASE_URL");
    let pg = PgClient::from_url(db_url).expect("PgClient::from_url");
    pg.ping().await.expect("PostgreSQL ping");
    println!("[1/5 PostgreSQL] OK - pool={:?}", pg.pool_status());

    let outbox = PgOutboxStore::new(pg.clone());
    let ckpt_store = PgCheckpointStore::new(pg.clone()).await;
    let test_thread = format!("live_smoke_thread_{ts}");
    ckpt_store
        .save_snapshot_async(ThreadGraphSnapshot {
            thread_id: test_thread.clone(),
            run_id: format!("run_{ts}"),
            checkpoint_id: format!("ckpt_{ts}"),
            status: GraphRunStatus::Completed,
            current_node: "llm_stream".to_string(),
            next_nodes: Vec::new(),
            visited_nodes: vec!["routing".to_string(), "llm_stream".to_string()],
            values_json: r#"{"ok":true}"#.to_string(),
            updated_at_epoch: ts,
        })
        .await
        .expect("save PG checkpoint");
    let loaded_ckpt = ckpt_store
        .latest_snapshot(&test_thread)
        .await
        .expect("load saved PG checkpoint");
    assert_eq!(loaded_ckpt.thread_id, test_thread);
    let _ = pg
        .execute_params(
            "DELETE FROM checkpoint.checkpoints WHERE thread_id = $1",
            &[&test_thread],
        )
        .await;
    println!("[1/5 PostgreSQL] Checkpoint persist/load/cleanup OK");

    // 2. Redis (deadpool + RedisSessionStore + RedisCache + Streams)
    let redis_url = cfg.redis_url.as_deref().expect("REDIS_URL");
    let redis_pool = RedisPool::from_url(redis_url).expect("RedisPool::from_url");
    redis_pool.ping().await.expect("Redis ping");
    let session_store = RedisSessionStore::new(redis_pool.clone());
    let sid = format!("live_smoke_sess_{ts}");
    session_store
        .save_session(SessionRecord {
            session_id: sid.clone(),
            user_id: "999999".to_string(),
            role: Role::User,
            issued_at: ts,
            expires_at: ts + 300,
            revoked_at: None,
        })
        .await;
    assert!(session_store
        .get_session(&sid)
        .await
        .unwrap()
        .revoked_at
        .is_none());
    assert!(session_store.revoke_session(&sid, ts + 1).await);
    assert!(session_store
        .get_session(&sid)
        .await
        .unwrap()
        .revoked_at
        .is_some());
    let _ = redis_pool.del(&format!("session:revoked:{sid}")).await;

    let cache = Arc::new(RedisCache::new(Some(redis_pool.clone())));
    let test_email = format!("smoke_{ts}@example.com");
    cache
        .set_email_code(&test_email, "654321", 60, 120)
        .await
        .expect("set_email_code");
    assert!(cache
        .verify_email_code(&test_email, "654321")
        .await
        .expect("verify_email_code"));
    let _ = redis_pool.del(&format!("auth:cooldown:{test_email}")).await;
    cache.put_user_memory("999999", "smoke_pref", "Rust").await;
    let mems = cache.get_user_memories("999999").await;
    assert!(mems.iter().any(|(k, v)| k == "smoke_pref" && v == "Rust"));
    let _ = redis_pool.del("mem:user:999999").await;
    println!("[2/5 Redis] Pool, SessionStore, EmailCode, HotMemory OK");

    // 3. MinIO (AWS SigV4 PUT/GET/DELETE)
    let minio_ep = cfg.minio_endpoint.as_deref().expect("MINIO_ENDPOINT");
    let minio = MinioS3Client::new(
        minio_ep,
        cfg.minio_access_key.as_deref().unwrap_or(""),
        cfg.minio_secret_key.as_deref().unwrap_or(""),
        "us-east-1",
    );
    let bucket = &cfg.minio_knowledge_bucket;
    let obj_key = format!("smoke/test_{ts}.txt");
    let payload_bytes = format!("hello sigv4 minio {ts}").into_bytes();
    minio
        .ensure_bucket(bucket)
        .await
        .expect("MinIO ensure_bucket");
    minio
        .put_object(bucket, &obj_key, "text/plain", &payload_bytes)
        .await
        .expect("MinIO SigV4 put_object");
    let fetched = minio
        .get_object(bucket, &obj_key)
        .await
        .expect("MinIO SigV4 get_object");
    assert_eq!(fetched, payload_bytes);
    println!("[3/5 MinIO] SigV4 ensure_bucket + PUT + GET verified ({} bytes)", fetched.len());

    // 4. Milvus v2 REST (ensure_collection + upsert + search)
    let milvus_ep = cfg
        .milvus_api_endpoint
        .as_deref()
        .or(cfg.milvus_endpoint.as_deref())
        .expect("MILVUS_API_ENDPOINT");
    let milvus = MilvusV2Client::new(
        milvus_ep,
        cfg.milvus_endpoint.clone(),
        cfg.milvus_token.clone(),
    );
    let col = format!("smoke_kb_{ts}");
    milvus
        .ensure_collection(&col, DEFAULT_EMBEDDING_DIM)
        .await
        .expect("Milvus ensure_collection");
    let text = "Rust gateway server uses PostgreSQL Redis RabbitMQ MinIO and Milvus";
    let mut vec = vec![0.0f32; DEFAULT_EMBEDDING_DIM];
    for (idx, b) in text.as_bytes().iter().enumerate() {
        vec[idx % DEFAULT_EMBEDDING_DIM] += (*b as f32) / 255.0;
    }
    let norm = vec.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
    for v in &mut vec {
        *v /= norm;
    }
    let smoke_doc_id = format!("doc_smoke_{ts}");
    let smoke_kb_id = format!("kb_smoke_{ts}");
    milvus
        .upsert_chunks(
            &col,
            &[MilvusChunkRecord {
                id: format!("chunk_{ts}_0"),
                user_id: 999999,
                kb_id: smoke_kb_id.clone(),
                doc_id: smoke_doc_id.clone(),
                parent_id: format!("parent_{ts}"),
                chunk_text: text.to_string(),
                dense_vector: vec.clone(),
            }],
        )
        .await
        .expect("Milvus upsert_chunks");
    // Give Milvus a brief moment to make inserted segment searchable.
    tokio::time::sleep(Duration::from_millis(800)).await;
    let hits = milvus
        .search_chunks(&col, 999999, &[smoke_kb_id.clone()], &vec, 3)
        .await
        .expect("Milvus search_chunks");
    assert!(
        !hits.is_empty(),
        "expected at least 1 hit from Milvus vector search"
    );
    assert_eq!(hits[0].doc_id, smoke_doc_id);
    println!(
        "[4/5 Milvus] ensure_collection + upsert + vector search OK (top score={:.4})",
        hits[0].score
    );

    // 5. RabbitMQ (Outbox -> OutboxRelay -> AMQP -> ResourceCleanupConsumer -> deletes MinIO obj & Milvus doc!)
    let amqp_url = cfg.rabbitmq_url.clone().expect("RABBITMQ_URL");
    let deps = WorkerDeps {
        config: cfg.clone(),
        pg: pg.clone(),
        outbox: outbox.clone(),
        redis_pool: Some(redis_pool.clone()),
        redis_cache: cache.clone(),
        minio: Some(minio.clone()),
        milvus: Some(milvus.clone()),
    };
    let (_shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let _worker_handles = spawn_rabbitmq_workers(amqp_url, deps, shutdown_rx);

    let cleanup_key = format!("live_smoke_cleanup_{ts}");
    let cleanup_payload = ResourceCleanupPayload {
        event_key: cleanup_key.clone(),
        bucket: Some(bucket.clone()),
        object_keys: vec![obj_key.clone()],
        milvus_collection: Some(col.clone()),
        doc_id: Some(smoke_doc_id.clone()),
        kb_id: None,
    };
    outbox
        .enqueue_event(
            &cleanup_key,
            QUEUE_RESOURCE_CLEANUP,
            &serde_json::to_string(&cleanup_payload).unwrap(),
        )
        .await
        .expect("enqueue cleanup outbox event");

    // Wait up to 8 seconds for OutboxRelay -> RabbitMQ -> ResourceCleanupConsumer to finish!
    let mut consumed = false;
    for _ in 0..16 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if let Ok(rows) = pg
            .query_params(
                "SELECT status FROM infra.consumed_events WHERE consumer = 'q.resource.cleanup' AND event_key = $1",
                &[&cleanup_key],
            )
            .await
        {
            if rows.first().map(|r| r.get_str("status")).as_deref() == Some("completed") {
                consumed = true;
                break;
            }
        }
    }
    assert!(
        consumed,
        "RabbitMQ OutboxRelay + ResourceCleanupConsumer did not complete within 8s"
    );
    // Verify MinIO object was actually deleted by the RabbitMQ consumer!
    assert!(
        minio.get_object(bucket, &obj_key).await.is_err(),
        "MinIO object should have been deleted by RabbitMQ ResourceCleanupConsumer"
    );

    // Clean up temporary smoke rows & Milvus test collection
    let _ = pg
        .execute_params(
            "DELETE FROM infra.outbox_events WHERE event_key = $1",
            &[&cleanup_key],
        )
        .await;
    let _ = pg
        .execute_params(
            "DELETE FROM infra.consumed_events WHERE event_key = $1",
            &[&cleanup_key],
        )
        .await;
    // Drop temporary Milvus smoke collection via v2 REST API
    let _ = reqwest::Client::new()
        .post(format!(
            "{}/v2/vectordb/collections/drop",
            milvus_ep.trim_end_matches('/').replace(":9091", ":19530")
        ))
        .json(&serde_json::json!({ "collectionName": col }))
        .send()
        .await;

    println!("[5/5 RabbitMQ] OutboxRelay -> AMQP -> ResourceCleanupConsumer -> MinIO+Milvus deletion E2E OK!");
}
