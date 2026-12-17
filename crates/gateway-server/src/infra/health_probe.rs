//! Readiness dependency probes for `/health/ready`.
//!
//! Uses live pooled infrastructure clients (`PgClient`, `RedisPool`, `MinioS3Client`,
//! `MilvusV2Client`) and an async TCP probe for RabbitMQ.

use std::fmt;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::config::GatewayConfig;
use crate::infra::milvus_v2::MilvusV2Client;
use crate::infra::minio_s3::MinioS3Client;
use crate::infra::redis_pool::RedisPool;
use crate::pg::PgClient;

/// Default connect, read, and write timeout for middleware network probes.
pub const DEFAULT_IO_TIMEOUT: Duration = Duration::from_secs(3);

/// PostgreSQL SSLRequest startup probe packet (length = 8, code = 80877103).
const POSTGRES_SSL_REQUEST: [u8; 8] = [0x00, 0x00, 0x00, 0x08, 0x04, 0xd2, 0x16, 0x2f];

async fn connect_async_with_timeout(
    addr: &str,
    timeout: Duration,
) -> Result<tokio::net::TcpStream, String> {
    tokio::time::timeout(timeout, tokio::net::TcpStream::connect(addr))
        .await
        .map_err(|_| format!("connect '{}' timed out after {:?}", addr, timeout))?
        .map_err(|e| format!("connect '{}' failed: {}", addr, e))
}

/// Aggregated readiness probe results across all core middleware dependencies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyProbeReport {
    pub postgres: Result<(), String>,
    pub redis: Result<(), String>,
    pub minio: Result<(), String>,
    pub milvus: Result<(), String>,
    pub rabbitmq: Result<(), String>,
}

impl DependencyProbeReport {
    pub fn is_all_ok(&self) -> bool {
        self.postgres.is_ok()
            && self.redis.is_ok()
            && self.minio.is_ok()
            && self.milvus.is_ok()
            && self.rabbitmq.is_ok()
    }
}

/// Live readiness probe for `/health/ready`, reusing initialized connection pools.
#[derive(Clone)]
pub struct HttpDependencyProbe {
    pub postgres_addr: Option<String>,
    pub redis_url: Option<String>,
    pub minio_endpoint: Option<String>,
    pub milvus_endpoint: Option<String>,
    pub rabbitmq_addr: Option<String>,
    pub timeout: Duration,
    pg_client: Option<PgClient>,
    redis_pool: Option<RedisPool>,
    minio_s3: Option<MinioS3Client>,
    milvus_v2: Option<MilvusV2Client>,
}

impl fmt::Debug for HttpDependencyProbe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpDependencyProbe")
            .field("postgres_addr", &self.postgres_addr)
            .field("redis_url", &self.redis_url)
            .field("minio_endpoint", &self.minio_endpoint)
            .field("milvus_endpoint", &self.milvus_endpoint)
            .field("rabbitmq_addr", &self.rabbitmq_addr)
            .field("timeout", &self.timeout)
            .field(
                "pooled",
                &(
                    self.pg_client.is_some(),
                    self.redis_pool.is_some(),
                    self.minio_s3.is_some(),
                    self.milvus_v2.is_some(),
                ),
            )
            .finish()
    }
}

impl HttpDependencyProbe {
    pub fn new(
        postgres_addr: Option<String>,
        redis_url: Option<String>,
        minio_endpoint: Option<String>,
        milvus_endpoint: Option<String>,
        rabbitmq_addr: Option<String>,
    ) -> Self {
        Self {
            postgres_addr,
            redis_url,
            minio_endpoint,
            milvus_endpoint,
            rabbitmq_addr,
            timeout: DEFAULT_IO_TIMEOUT,
            pg_client: None,
            redis_pool: None,
            minio_s3: None,
            milvus_v2: None,
        }
    }

    pub fn from_config(config: &GatewayConfig) -> Option<Self> {
        Self::from_config_with_pools(config, None, None, None, None)
    }

    /// Build a live probe reusing already-initialized connection pools whenever available.
    pub fn from_config_with_pools(
        config: &GatewayConfig,
        pg_client: Option<PgClient>,
        redis_pool: Option<RedisPool>,
        minio_s3: Option<MinioS3Client>,
        milvus_v2: Option<MilvusV2Client>,
    ) -> Option<Self> {
        if config.postgres_addr.is_none()
            && config.redis_url.is_none()
            && config.minio_endpoint.is_none()
            && config.milvus_endpoint.is_none()
            && config.rabbitmq_addr.is_none()
            && pg_client.is_none()
            && redis_pool.is_none()
            && minio_s3.is_none()
            && milvus_v2.is_none()
        {
            return None;
        }
        let mut probe = Self::new(
            config.postgres_addr.clone(),
            config.redis_url.clone(),
            config.minio_endpoint.clone(),
            config.milvus_endpoint.clone(),
            config.rabbitmq_addr.clone(),
        );
        probe.pg_client = pg_client;
        probe.redis_pool = redis_pool;
        probe.minio_s3 = minio_s3;
        probe.milvus_v2 = milvus_v2;
        Some(probe)
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Probe PostgreSQL via pooled [`PgClient::ping`], falling back to TCP + SSLRequest.
    pub async fn probe_postgres(&self) -> Result<(), String> {
        if let Some(ref pg) = self.pg_client {
            return pg.ping().await;
        }
        let Some(ref addr) = self.postgres_addr else {
            return Ok(());
        };
        let mut stream = connect_async_with_timeout(addr, self.timeout).await?;
        tokio::time::timeout(self.timeout, async {
            stream
                .write_all(&POSTGRES_SSL_REQUEST)
                .await
                .map_err(|e| format!("postgres startup probe write failed: {}", e))?;
            stream
                .flush()
                .await
                .map_err(|e| format!("postgres startup probe flush failed: {}", e))?;
            let mut reply = [0u8; 1];
            match stream.read(&mut reply).await {
                Ok(1) if reply[0] == b'S' || reply[0] == b'N' => Ok(()),
                Ok(1) => Err(format!(
                    "postgres startup probe unexpected response byte: 0x{:02x}",
                    reply[0]
                )),
                Ok(0) => Err("postgres closed connection during startup probe".to_string()),
                Ok(_) => Ok(()),
                Err(e) => Err(format!("postgres startup probe read failed: {}", e)),
            }
        })
        .await
        .map_err(|_| format!("postgres startup probe timed out after {:?}", self.timeout))?
    }

    /// Probe Redis via pooled [`RedisPool::ping`].
    pub async fn probe_redis(&self) -> Result<(), String> {
        if let Some(ref pool) = self.redis_pool {
            return pool.ping().await;
        }
        let Some(ref url) = self.redis_url else {
            return Ok(());
        };
        RedisPool::from_url(url)?.ping().await
    }

    /// Probe MinIO via [`MinioS3Client::health_check`] (`GET /minio/health/live`).
    pub async fn probe_minio(&self) -> Result<(), String> {
        if let Some(ref client) = self.minio_s3 {
            return client.health_check().await;
        }
        let Some(ref ep) = self.minio_endpoint else {
            return Ok(());
        };
        MinioS3Client::new(ep, "", "", "us-east-1")
            .health_check()
            .await
    }

    /// Probe Milvus via [`MilvusV2Client::health_check`] (`GET /healthz`).
    pub async fn probe_milvus(&self) -> Result<(), String> {
        if let Some(ref client) = self.milvus_v2 {
            return client.health_check().await;
        }
        let Some(ref ep) = self.milvus_endpoint else {
            return Ok(());
        };
        MilvusV2Client::new(ep, None, None).health_check().await
    }

    /// Probe RabbitMQ via real AMQP 0-9-1 protocol header handshake (`AMQP\x00\x00\x09\x01`).
    pub async fn probe_rabbitmq(&self) -> Result<(), String> {
        const AMQP_091_HEADER: [u8; 8] = *b"AMQP\x00\x00\x09\x01";
        let Some(ref addr) = self.rabbitmq_addr else {
            return Ok(());
        };
        let mut stream = connect_async_with_timeout(addr, self.timeout).await?;
        tokio::time::timeout(self.timeout, async {
            stream
                .write_all(&AMQP_091_HEADER)
                .await
                .map_err(|e| format!("rabbitmq AMQP header write failed: {}", e))?;
            stream
                .flush()
                .await
                .map_err(|e| format!("rabbitmq AMQP header flush failed: {}", e))?;
            // RabbitMQ replies with an AMQP Method Frame (type=1, channel=0, len, class=10, method=10)
            let mut hdr = [0u8; 11];
            tokio::io::AsyncReadExt::read_exact(&mut stream, &mut hdr)
                .await
                .map_err(|e| format!("rabbitmq AMQP Connection.Start read failed: {}", e))?;
            let frame_type = hdr[0];
            let class_id = u16::from_be_bytes([hdr[7], hdr[8]]);
            let method_id = u16::from_be_bytes([hdr[9], hdr[10]]);
            if frame_type == 1 && class_id == 10 && method_id == 10 {
                Ok(())
            } else {
                Err(format!(
                    "rabbitmq unexpected AMQP handshake frame (type={}, class={}, method={})",
                    frame_type, class_id, method_id
                ))
            }
        })
        .await
        .map_err(|_| format!("rabbitmq AMQP handshake timed out after {:?}", self.timeout))?
    }

    /// Execute all 5 dependency checks concurrently and return a structured report.
    pub async fn check_all(&self) -> DependencyProbeReport {
        let (postgres, redis, minio, milvus, rabbitmq) = tokio::join!(
            self.probe_postgres(),
            self.probe_redis(),
            self.probe_minio(),
            self.probe_milvus(),
            self.probe_rabbitmq(),
        );
        DependencyProbeReport {
            postgres,
            redis,
            minio,
            milvus,
            rabbitmq,
        }
    }
}
