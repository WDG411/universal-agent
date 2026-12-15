//! Executable entrypoint for `gateway-server`.

use std::env;
use std::process;

use gateway_server::build_production_app;
use gateway_server::config::GatewayConfig;
use gateway_server::http::serve;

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
    let listen_addr = config.gateway_listen_addr.clone();
    let app = match build_production_app(config).await {
        Ok(app) => app,
        Err(err) => {
            eprintln!("gateway-server startup failed: {}", err);
            process::exit(1);
        }
    };

    if check_only {
        println!("{}", app.health_response().body);
        return;
    }

    if let (Some(amqp_url), Some(pg), Some(outbox)) = (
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
        gateway_server::infra::rabbitmq_worker::spawn_rabbitmq_workers(amqp_url, deps);
        eprintln!("gateway-server spawned RabbitMQ outbox relay & 5 queue consumers");
    }

    eprintln!("gateway-server listening on {}", listen_addr);
    if let Err(err) = serve(app).await {
        eprintln!("gateway-server fatal error: {}", err);
        process::exit(1);
    }
}
