//! Executable entrypoint for `gateway-server`.

use std::env;
use std::process;
use std::time::Duration;

use gateway_server::build_production_app;
use gateway_server::config::GatewayConfig;
use gateway_server::http_server::{serve_with_shutdown, shutdown_signal};

#[tokio::main]
async fn main() {
    let config = match GatewayConfig::from_env() {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("gateway-server configuration error: {}", err);
            process::exit(1);
        }
    };

    let check_only = env::args().any(|arg| arg == "--check-config");
    if check_only {
        println!(
            "{{\"status\":\"ok\",\"mode\":\"check-config\",\"listen_addr\":\"{}\"}}",
            config.gateway_listen_addr
        );
        return;
    }

    let listen_addr = config.gateway_listen_addr.clone();
    let app = match build_production_app(config).await {
        Ok(app) => app,
        Err(err) => {
            eprintln!("gateway-server startup failed: {}", err);
            process::exit(1);
        }
    };

    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let signal_tx = shutdown_tx.clone();
    tokio::spawn(async move {
        shutdown_signal().await;
        let _ = signal_tx.send(true);
    });

    let worker_handles = if let (Some(amqp_url), Some(pg), Some(outbox)) = (
        app.config.rabbitmq_url.clone(),
        app.pg.clone(),
        app.outbox.clone(),
    ) {
        let deps = gateway_server::infra::rabbitmq_worker::WorkerDeps {
            config: app.config.clone(),
            pg,
            outbox,
            redis_pool: app.redis_pool.clone(),
            redis_cache: app.redis_cache.clone(),
            minio: app.minio_s3.clone(),
            milvus: app.milvus_v2.clone(),
        };
        let handles = gateway_server::infra::rabbitmq_worker::spawn_rabbitmq_workers(
            amqp_url,
            deps,
            shutdown_rx.clone(),
        );
        eprintln!("gateway-server spawned RabbitMQ outbox relay & 5 queue consumers on main runtime");
        handles
    } else {
        Vec::new()
    };

    eprintln!("gateway-server listening on {}", listen_addr);
    let serve_res = serve_with_shutdown(app, shutdown_rx).await;
    let _ = shutdown_tx.send(true);

    if !worker_handles.is_empty() {
        let drain = async {
            for h in worker_handles {
                let _ = h.await;
            }
        };
        if tokio::time::timeout(Duration::from_secs(10), drain).await.is_err() {
            eprintln!("gateway-server timed out waiting for RabbitMQ workers to drain (10s)");
        }
    }

    if let Err(err) = serve_res {
        eprintln!("gateway-server fatal error: {}", err);
        process::exit(1);
    }
}
