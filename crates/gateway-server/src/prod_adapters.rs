//! Readiness dependency probes for `/health/ready` and legacy test-compatibility adapters.
//!
//! Production traffic uses pooled clients in `crate::infra` (`PgClient`, `RedisPool`,
//! `MinioS3Client`, `MilvusV2Client`). [`HttpDependencyProbe`] prioritizes those live pools
//! via [`HttpDependencyProbe::from_config_with_pools`] and only falls back to direct probes
//! when a pool handle is absent (e.g., loopback mock tests).

use std::fmt;
use std::io::BufRead;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::OnceLock;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};

use crate::config::GatewayConfig;
use crate::infra::milvus_v2::MilvusV2Client;
use crate::infra::minio_s3::MinioS3Client;
use crate::infra::redis_pool::RedisPool;
use crate::json::{json_string, parse_json};
use crate::mq::{MilvusClient, MinioClient};
use crate::pg::PgClient;
use crate::streams::{EventKind, RedisStreamBackend, StreamError, StreamEvent, StreamId};

/// Default connect, read, and write timeout for middleware network probes.
pub const DEFAULT_IO_TIMEOUT: Duration = Duration::from_secs(3);

/// PostgreSQL SSLRequest startup probe packet (length = 8, code = 80877103).
const POSTGRES_SSL_REQUEST: [u8; 8] = [0x00, 0x00, 0x00, 0x08, 0x04, 0xd2, 0x16, 0x2f];

/// Open a TCP connection to `addr` with connect, read, and write timeouts applied.
pub fn connect_with_timeout(addr: &str, timeout: Duration) -> Result<TcpStream, String> {
    let addrs = addr.to_socket_addrs().map_err(|e| format!("resolve '{}' failed: {}", addr, e))?;
    let mut last_err = None;
    for sock in addrs {
        match TcpStream::connect_timeout(&sock, timeout) {
            Ok(stream) => {
                stream.set_read_timeout(Some(timeout)).map_err(|e| format!("set read timeout failed: {}", e))?;
                stream.set_write_timeout(Some(timeout)).map_err(|e| format!("set write timeout failed: {}", e))?;
                return Ok(stream);
            }
            Err(e) => last_err = Some(format!("connect '{}' failed: {}", sock, e)),
        }
    }
    Err(last_err.unwrap_or_else(|| format!("no socket addresses resolved for '{}'", addr)))
}

fn normalize_http_base(raw: &str, default_port: u16) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("empty HTTP endpoint".to_string());
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Ok(trimmed.to_string());
    }
    let (authority, rest) = trimmed.find('/').map_or((trimmed, ""), |i| (&trimmed[..i], &trimmed[i..]));
    if authority.contains(':') {
        Ok(format!("http://{}{}", authority, rest))
    } else {
        Ok(format!("http://{}:{}{}", authority, default_port, rest))
    }
}

fn shared_async_http_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .no_proxy()
                .build()
                .map_err(|e| format!("build async http client failed: {}", e))
        })
        .as_ref()
        .map_err(|e| e.clone())
}

async fn connect_async_with_timeout(
    addr: &str,
    timeout: Duration,
) -> Result<tokio::net::TcpStream, String> {
    tokio::time::timeout(timeout, tokio::net::TcpStream::connect(addr))
        .await
        .map_err(|_| format!("connect '{}' timed out after {:?}", addr, timeout))?
        .map_err(|e| format!("connect '{}' failed: {}", addr, e))
}

// ============================================================================
// HttpDependencyProbe (PostgreSQL, Redis, MinIO, Milvus, RabbitMQ)
// ============================================================================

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

/// Live readiness probe for `/health/ready`, prioritizing pooled infrastructure clients.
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
            .field("pooled", &(self.pg_client.is_some(), self.redis_pool.is_some(), self.minio_s3.is_some(), self.milvus_v2.is_some()))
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
        let Some(ref addr) = self.postgres_addr else { return Ok(()) };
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

    /// Probe Redis via pooled [`RedisPool::ping`], falling back to direct RESP2 `PING`.
    pub async fn probe_redis(&self) -> Result<(), String> {
        if let Some(ref pool) = self.redis_pool {
            return pool.ping().await;
        }
        let Some(ref url) = self.redis_url else { return Ok(()) };
        TcpRedisStreamBackend::from_url(url)?
            .with_timeout(self.timeout)
            .ping()
            .await
    }

    /// Probe MinIO via pooled [`MinioS3Client`] (`GET /minio/health/live`).
    pub async fn probe_minio(&self) -> Result<(), String> {
        if let Some(ref client) = self.minio_s3 {
            return client.health_check().await;
        }
        let Some(ref ep) = self.minio_endpoint else { return Ok(()) };
        HttpMinioClient::new(ep)
            .with_timeout(self.timeout)
            .health_check()
            .await
    }

    /// Probe Milvus via pooled [`MilvusV2Client`] (`GET /healthz`).
    pub async fn probe_milvus(&self) -> Result<(), String> {
        if let Some(ref client) = self.milvus_v2 {
            return client.health_check().await;
        }
        let Some(ref ep) = self.milvus_endpoint else { return Ok(()) };
        HttpMilvusClient::new(ep)
            .with_timeout(self.timeout)
            .health_check()
            .await
    }

    /// Probe RabbitMQ via TCP connect check.
    pub async fn probe_rabbitmq(&self) -> Result<(), String> {
        let Some(ref addr) = self.rabbitmq_addr else { return Ok(()) };
        let _stream = connect_async_with_timeout(addr, self.timeout).await?;
        Ok(())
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

// ============================================================================
// Legacy RESP2 & HTTP Test-Compatibility Adapters
// (Production uses `infra::redis_pool`, `infra::minio_s3`, `infra::milvus_v2`;
//  retained for `tests/prod_adapters_tests.rs` integration suite compatibility.)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RespValue {
    SimpleString(String),
    Error(String),
    Integer(i64),
    BulkString(Vec<u8>),
    Null,
    Array(Vec<RespValue>),
}

impl RespValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            RespValue::SimpleString(s) => Some(s.as_str()),
            RespValue::BulkString(b) => std::str::from_utf8(b).ok(),
            _ => None,
        }
    }
}

pub fn encode_resp_command(args: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(format!("*{}\r\n", args.len()).as_bytes());
    for arg in args {
        out.extend_from_slice(format!("${}\r\n", arg.len()).as_bytes());
        out.extend_from_slice(arg.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out
}

pub fn decode_resp<R: BufRead>(reader: &mut R) -> Result<RespValue, String> {
    let mut line = Vec::new();
    let n = reader.read_until(b'\n', &mut line).map_err(|e| format!("RESP2 read failed: {}", e))?;
    if n == 0 {
        return Err("unexpected EOF while reading RESP2 frame".to_string());
    }
    if line.ends_with(b"\r\n") { line.truncate(line.len() - 2); }
    else if line.ends_with(b"\n") { line.truncate(line.len() - 1); }
    let (prefix, rest) = line.split_first().ok_or_else(|| "empty RESP2 frame".to_string())?;
    let payload = std::str::from_utf8(rest).map_err(|e| format!("invalid UTF-8 in RESP2 header: {}", e))?;
    match *prefix {
        b'+' => Ok(RespValue::SimpleString(payload.to_string())),
        b'-' => Ok(RespValue::Error(payload.to_string())),
        b':' => payload.parse::<i64>().map(RespValue::Integer).map_err(|_| format!("invalid RESP2 integer: '{}'", payload)),
        b'$' => {
            let len = payload.parse::<i64>().map_err(|_| format!("invalid RESP2 bulk length: '{}'", payload))?;
            if len < 0 { return Ok(RespValue::Null); }
            let mut buf = vec![0u8; len as usize];
            if len > 0 { reader.read_exact(&mut buf).map_err(|e| format!("RESP2 bulk read failed: {}", e))?; }
            let mut crlf = [0u8; 2];
            reader.read_exact(&mut crlf).map_err(|e| format!("RESP2 bulk CRLF read failed: {}", e))?;
            if crlf != *b"\r\n" { return Err("RESP2 bulk string missing CRLF terminator".to_string()); }
            Ok(RespValue::BulkString(buf))
        }
        b'*' => {
            let len = payload.parse::<i64>().map_err(|_| format!("invalid RESP2 array length: '{}'", payload))?;
            if len < 0 { return Ok(RespValue::Null); }
            let mut items = Vec::with_capacity(len as usize);
            for _ in 0..len { items.push(decode_resp(reader)?); }
            Ok(RespValue::Array(items))
        }
        other => Err(format!("unknown RESP2 type byte: 0x{:02x}", other)),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedisEndpointConfig {
    pub addr: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub db: Option<u32>,
    pub timeout: Duration,
}

impl RedisEndpointConfig {
    pub fn parse_url(url: &str) -> Result<Self, String> {
        let trimmed = url.trim();
        if trimmed.is_empty() { return Err("empty REDIS_URL".to_string()); }
        if trimmed.starts_with("rediss://") { return Err("TLS rediss:// is not supported by TCP adapter; use redis://".to_string()); }
        let body = trimmed.strip_prefix("redis://").unwrap_or(trimmed);
        let (auth_part, host_and_db) = body.rsplit_once('@').map_or((None, body), |(a, r)| (Some(a), r));
        let (username, password) = match auth_part {
            Some(auth) => match auth.split_once(':') {
                Some((u, p)) => ((!u.is_empty()).then(|| u.to_string()), (!p.is_empty()).then(|| p.to_string())),
                None => (None, (!auth.is_empty()).then(|| auth.to_string())),
            },
            None => (None, None),
        };
        let (host_port, db) = match host_and_db.split_once('/') {
            Some((hp, d)) if !d.trim().is_empty() => (hp, Some(d.trim().parse::<u32>().map_err(|_| format!("invalid Redis DB index '{}'", d.trim()))?)),
            Some((hp, _)) => (hp, None),
            None => (host_and_db, None),
        };
        if host_port.is_empty() { return Err(format!("missing host in REDIS_URL '{}'", url)); }
        let addr = if host_port.contains(':') { host_port.to_string() } else { format!("{}:6379", host_port) };
        Ok(Self { addr, username, password, db, timeout: DEFAULT_IO_TIMEOUT })
    }
}

/// Legacy RESP2 Redis Streams client (production uses [`RedisPool`]).
#[derive(Debug, Clone)]
pub struct TcpRedisStreamBackend {
    config: RedisEndpointConfig,
}

impl TcpRedisStreamBackend {
    pub fn from_url(url: &str) -> Result<Self, String> {
        Ok(Self { config: RedisEndpointConfig::parse_url(url)? })
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.config.timeout = timeout;
        self
    }

    async fn decode_resp_async<R: tokio::io::AsyncBufRead + Unpin + Send>(
        reader: &mut R,
    ) -> Result<RespValue, String> {
        Box::pin(async move {
            let mut line = Vec::new();
            let n = reader
                .read_until(b'\n', &mut line)
                .await
                .map_err(|e| format!("RESP2 read failed: {}", e))?;
            if n == 0 {
                return Err("unexpected EOF while reading RESP2 frame".to_string());
            }
            if line.ends_with(b"\r\n") {
                line.truncate(line.len() - 2);
            } else if line.ends_with(b"\n") {
                line.truncate(line.len() - 1);
            }
            let (prefix, rest) = line
                .split_first()
                .ok_or_else(|| "empty RESP2 frame".to_string())?;
            let payload = std::str::from_utf8(rest)
                .map_err(|e| format!("invalid UTF-8 in RESP2 header: {}", e))?;
            match *prefix {
                b'+' => Ok(RespValue::SimpleString(payload.to_string())),
                b'-' => Ok(RespValue::Error(payload.to_string())),
                b':' => payload
                    .parse::<i64>()
                    .map(RespValue::Integer)
                    .map_err(|_| format!("invalid RESP2 integer: '{}'", payload)),
                b'$' => {
                    let len = payload
                        .parse::<i64>()
                        .map_err(|_| format!("invalid RESP2 bulk length: '{}'", payload))?;
                    if len < 0 {
                        return Ok(RespValue::Null);
                    }
                    let mut buf = vec![0u8; len as usize];
                    if len > 0 {
                        reader
                            .read_exact(&mut buf)
                            .await
                            .map_err(|e| format!("RESP2 bulk read failed: {}", e))?;
                    }
                    let mut crlf = [0u8; 2];
                    reader
                        .read_exact(&mut crlf)
                        .await
                        .map_err(|e| format!("RESP2 bulk CRLF read failed: {}", e))?;
                    if crlf != *b"\r\n" {
                        return Err("RESP2 bulk string missing CRLF terminator".to_string());
                    }
                    Ok(RespValue::BulkString(buf))
                }
                b'*' => {
                    let len = payload
                        .parse::<i64>()
                        .map_err(|_| format!("invalid RESP2 array length: '{}'", payload))?;
                    if len < 0 {
                        return Ok(RespValue::Null);
                    }
                    let mut items = Vec::with_capacity(len as usize);
                    for _ in 0..len {
                        items.push(Self::decode_resp_async(reader).await?);
                    }
                    Ok(RespValue::Array(items))
                }
                other => Err(format!("unknown RESP2 type byte: 0x{:02x}", other)),
            }
        })
        .await
    }

    async fn execute_command_async(&self, args: Vec<String>) -> Result<RespValue, String> {
        let timeout = self.config.timeout;
        let addr = self.config.addr.clone();
        let stream = tokio::time::timeout(timeout, tokio::net::TcpStream::connect(&addr))
            .await
            .map_err(|_| format!("redis connect timeout ({})", addr))?
            .map_err(|e| format!("redis connect {} failed: {}", addr, e))?;
        let (read_half, mut write_half) = stream.into_split();
        let mut reader = tokio::io::BufReader::new(read_half);

        async fn send_cmd(
            w: &mut tokio::net::tcp::OwnedWriteHalf,
            r: &mut tokio::io::BufReader<tokio::net::tcp::OwnedReadHalf>,
            timeout: Duration,
            cmd: &[&str],
        ) -> Result<RespValue, String> {
            let encoded = encode_resp_command(cmd);
            tokio::time::timeout(timeout, async {
                w.write_all(&encoded)
                    .await
                    .map_err(|e| format!("redis {} write failed: {}", cmd[0], e))?;
                w.flush()
                    .await
                    .map_err(|e| format!("redis {} flush failed: {}", cmd[0], e))?;
                TcpRedisStreamBackend::decode_resp_async(r).await
            })
            .await
            .map_err(|_| format!("redis {} timeout", cmd[0]))?
        }

        if let Some(ref password) = self.config.password {
            let reply = match self.config.username {
                Some(ref u) => {
                    send_cmd(&mut write_half, &mut reader, timeout, &["AUTH", u.as_str(), password])
                        .await?
                }
                None => send_cmd(&mut write_half, &mut reader, timeout, &["AUTH", password]).await?,
            };
            if let RespValue::Error(err) = reply {
                return Err(format!("redis AUTH error: {}", err));
            }
        }
        if let Some(db) = self.config.db.filter(|&d| d > 0) {
            let db_str = db.to_string();
            if let RespValue::Error(err) =
                send_cmd(&mut write_half, &mut reader, timeout, &["SELECT", &db_str]).await?
            {
                return Err(format!("redis SELECT error: {}", err));
            }
        }
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        send_cmd(&mut write_half, &mut reader, timeout, &refs).await
    }

    pub async fn xread(
        &self,
        stream_key: &str,
        last_event_id: Option<&str>,
        count: usize,
    ) -> Result<Vec<StreamEvent>, StreamError> {
        let start_id = match last_event_id {
            Some(raw) if !raw.trim().is_empty() => StreamId::parse(raw)?.to_string(),
            _ => "0-0".to_string(),
        };
        let args = if count > 0 {
            vec![
                "XREAD".to_string(),
                "COUNT".to_string(),
                count.to_string(),
                "STREAMS".to_string(),
                stream_key.to_string(),
                start_id,
            ]
        } else {
            vec![
                "XREAD".to_string(),
                "STREAMS".to_string(),
                stream_key.to_string(),
                start_id,
            ]
        };
        let resp = self
            .execute_command_async(args)
            .await
            .map_err(StreamError::BackendUnavailable)?;
        parse_xread_response(stream_key, resp)
    }
}

fn parse_event_kind(raw: &str) -> EventKind {
    match raw {
        "chat_done" => EventKind::ChatDone,
        "compliance_violation" => EventKind::ComplianceViolation,
        "android_release" => EventKind::AndroidRelease,
        "config_refresh" => EventKind::ConfigRefresh,
        _ => EventKind::ChatDelta,
    }
}

fn parse_xread_response(default_key: &str, resp: RespValue) -> Result<Vec<StreamEvent>, StreamError> {
    match resp {
        RespValue::Null => Ok(Vec::new()),
        RespValue::Error(e) => Err(StreamError::BackendUnavailable(format!("XREAD error: {}", e))),
        RespValue::Array(streams) => {
            let mut out = Vec::new();
            for stream_item in streams {
                let RespValue::Array(pair) = stream_item else { continue };
                if pair.len() != 2 { continue; }
                let key = pair[0].as_str().unwrap_or(default_key).to_string();
                let RespValue::Array(entries) = &pair[1] else { continue };
                for entry in entries {
                    let RespValue::Array(ep) = entry else { continue };
                    if ep.len() != 2 { continue; }
                    let id_str = ep[0].as_str().ok_or_else(|| StreamError::BackendUnavailable("XREAD entry missing id".to_string()))?;
                    let id = StreamId::parse(id_str)?;
                    let RespValue::Array(fields) = &ep[1] else { continue };
                    let (mut kind, mut data_json) = (EventKind::ChatDelta, String::new());
                    for chunk in fields.chunks_exact(2) {
                        match chunk[0].as_str().unwrap_or("") {
                            "event" => kind = parse_event_kind(chunk[1].as_str().unwrap_or("")),
                            "data" => data_json = chunk[1].as_str().unwrap_or("").to_string(),
                            _ => {}
                        }
                    }
                    out.push(StreamEvent { id, stream_key: key.clone(), event: kind, data_json });
                }
            }
            Ok(out)
        }
        other => Err(StreamError::BackendUnavailable(format!("unexpected XREAD response: {:?}", other))),
    }
}

#[async_trait::async_trait]
impl RedisStreamBackend for TcpRedisStreamBackend {
    async fn xadd(
        &self,
        stream_key: &str,
        event: EventKind,
        data_json: String,
    ) -> Result<StreamEvent, StreamError> {
        let args = vec![
            "XADD".to_string(),
            stream_key.to_string(),
            "*".to_string(),
            "event".to_string(),
            event.as_str().to_string(),
            "data".to_string(),
            data_json.clone(),
        ];
        let resp = self
            .execute_command_async(args)
            .await
            .map_err(StreamError::BackendUnavailable)?;
        match resp {
            RespValue::Error(e) => Err(StreamError::BackendUnavailable(format!("XADD error: {}", e))),
            val => {
                let id_str = val.as_str().ok_or_else(|| {
                    StreamError::BackendUnavailable(format!("unexpected XADD reply: {:?}", val))
                })?;
                Ok(StreamEvent {
                    id: StreamId::parse(id_str)?,
                    stream_key: stream_key.to_string(),
                    event,
                    data_json,
                })
            }
        }
    }

    async fn xrange_after(
        &self,
        stream_key: &str,
        after_id: Option<StreamId>,
        limit: usize,
    ) -> Result<Vec<StreamEvent>, StreamError> {
        self.xread(stream_key, after_id.map(|id| id.to_string()).as_deref(), limit)
            .await
    }

    async fn xtrim(&self, stream_key: &str, max_len: usize) -> Result<usize, StreamError> {
        let args = vec![
            "XTRIM".to_string(),
            stream_key.to_string(),
            "MAXLEN".to_string(),
            "~".to_string(),
            max_len.to_string(),
        ];
        match self
            .execute_command_async(args)
            .await
            .map_err(StreamError::BackendUnavailable)?
        {
            RespValue::Integer(n) if n >= 0 => Ok(n as usize),
            RespValue::Error(e) => {
                Err(StreamError::BackendUnavailable(format!("XTRIM error: {}", e)))
            }
            other => Err(StreamError::BackendUnavailable(format!(
                "unexpected XTRIM reply: {:?}",
                other
            ))),
        }
    }

    async fn ping(&self) -> Result<(), String> {
        match self.execute_command_async(vec!["PING".to_string()]).await? {
            RespValue::SimpleString(s) if s.eq_ignore_ascii_case("PONG") => Ok(()),
            RespValue::BulkString(b)
                if std::str::from_utf8(&b)
                    .map(|s| s.eq_ignore_ascii_case("PONG"))
                    .unwrap_or(false) =>
            {
                Ok(())
            }
            RespValue::Error(e) => Err(format!("redis PING error: {}", e)),
            other => Err(format!("unexpected redis PING reply: {:?}", other)),
        }
    }
}

/// Legacy MinIO HTTP client backed by shared async `reqwest::Client` (production uses [`MinioS3Client`]).
#[derive(Debug, Clone)]
pub struct HttpMinioClient {
    endpoint: String,
    access_key: Option<String>,
    _secret_key: Option<String>,
    timeout: Duration,
}

impl HttpMinioClient {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self { endpoint: endpoint.into(), access_key: None, _secret_key: None, timeout: DEFAULT_IO_TIMEOUT }
    }
    pub fn with_timeout(mut self, timeout: Duration) -> Self { self.timeout = timeout; self }
    pub fn with_credentials(mut self, access_key: Option<String>, secret_key: Option<String>) -> Self {
        self.access_key = access_key;
        self._secret_key = secret_key;
        self
    }
}

#[async_trait::async_trait]
impl MinioClient for HttpMinioClient {
    async fn delete_objects(&self, bucket: &str, keys: &[String]) -> Result<usize, String> {
        if keys.is_empty() { return Ok(0); }
        let bucket_clean = bucket.trim_matches('/');
        if bucket_clean.is_empty() { return Err("minio bucket name cannot be empty".to_string()); }
        let base = normalize_http_base(&self.endpoint, 9000)?;
        let http = shared_async_http_client()?;
        let mut deleted = 0usize;
        for key in keys {
            let path = format!("/{}/{}", bucket_clean, key.trim_start_matches('/'));
            let mut req = http.delete(format!("{}{}", base, path)).timeout(self.timeout);
            if let Some(ref ak) = self.access_key { req = req.header("X-Minio-Access-Key", ak.as_str()); }
            let resp = req.send().await.map_err(|e| format!("minio DELETE {} failed: {}", path, e))?;
            let status = resp.status().as_u16();
            if (200..=299).contains(&status) { deleted += 1; }
            else if status != 404 {
                let body = resp.text().await.unwrap_or_default();
                return Err(format!("minio DELETE {} failed with HTTP {}: {}", path, status, body.trim()));
            }
        }
        Ok(deleted)
    }

    async fn health_check(&self) -> Result<(), String> {
        let base = normalize_http_base(&self.endpoint, 9000)?;
        let resp = shared_async_http_client()?
            .get(format!("{}/minio/health/live", base))
            .timeout(self.timeout)
            .send()
            .await
            .map_err(|e| format!("minio /minio/health/live failed: {}", e))?;
        let status = resp.status().as_u16();
        if (200..=299).contains(&status) { Ok(()) } else { Err(format!("minio /minio/health/live returned HTTP {}", status)) }
    }
}

/// Legacy Milvus HTTP client backed by shared async `reqwest::Client` (production uses [`MilvusV2Client`]).
#[derive(Debug, Clone)]
pub struct HttpMilvusClient {
    endpoint: String,
    health_endpoint: Option<String>,
    token: Option<String>,
    timeout: Duration,
}

impl HttpMilvusClient {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self { endpoint: endpoint.into(), health_endpoint: None, token: None, timeout: DEFAULT_IO_TIMEOUT }
    }
    pub fn with_token(mut self, token: Option<String>) -> Self { self.token = token; self }
    pub fn with_timeout(mut self, timeout: Duration) -> Self { self.timeout = timeout; self }
}

#[async_trait::async_trait]
impl MilvusClient for HttpMilvusClient {
    async fn delete_entities(&self, collection: &str, ids: &[String]) -> Result<usize, String> {
        if ids.is_empty() { return Ok(0); }
        if collection.trim().is_empty() { return Err("milvus collection name cannot be empty".to_string()); }
        let id_list = format!("[{}]", ids.iter().map(|id| json_string(id)).collect::<Vec<_>>().join(","));
        let payload = format!(r#"{{"collectionName":{},"filter":{}}}"#, json_string(collection), json_string(&format!("id in {}", id_list)));
        let base = normalize_http_base(&self.endpoint, 19530)?;
        let mut req = shared_async_http_client()?
            .post(format!("{}/v2/vectordb/entities/delete", base))
            .timeout(self.timeout)
            .header("Content-Type", "application/json")
            .body(payload);
        if let Some(ref token) = self.token { req = req.header("Authorization", format!("Bearer {}", token)); }
        let resp = req.send().await.map_err(|e| format!("milvus delete_entities failed: {}", e))?;
        let status = resp.status().as_u16();
        let body = resp.text().await.unwrap_or_default();
        if !(200..=299).contains(&status) {
            return Err(format!("milvus delete_entities returned HTTP {}: {}", status, body.trim()));
        }
        if let Ok(json) = parse_json(&body) {
            if let Some(code) = json.get_u64("code").filter(|&c| c != 0) {
                return Err(format!("milvus API error code {}: {}", code, json.get_str("message").unwrap_or("unknown milvus error")));
            }
            if let Some(cnt) = json.get("data").and_then(|d| d.get_u64("deleteCount")) {
                return Ok(cnt as usize);
            }
        }
        Ok(ids.len())
    }

    async fn health_check(&self) -> Result<(), String> {
        let base = normalize_http_base(self.health_endpoint.as_deref().unwrap_or(self.endpoint.as_str()), 9091)?;
        let resp = shared_async_http_client()?
            .get(format!("{}/healthz", base))
            .timeout(self.timeout)
            .send()
            .await
            .map_err(|e| format!("milvus /healthz failed: {}", e))?;
        let status = resp.status().as_u16();
        if (200..=299).contains(&status) { Ok(()) } else { Err(format!("milvus /healthz returned HTTP {}", status)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn resp2_encode_and_decode_roundtrip() {
        let encoded = encode_resp_command(&["XADD", "stream:chat:1", "*", "event", "chat_delta"]);
        assert_eq!(String::from_utf8(encoded).unwrap(), "*5\r\n$4\r\nXADD\r\n$13\r\nstream:chat:1\r\n$1\r\n*\r\n$5\r\nevent\r\n$10\r\nchat_delta\r\n");
        let mut cursor = Cursor::new(&b"*2\r\n+PONG\r\n:42\r\n"[..]);
        assert_eq!(decode_resp(&mut cursor).unwrap(), RespValue::Array(vec![RespValue::SimpleString("PONG".into()), RespValue::Integer(42)]));
        assert_eq!(decode_resp(&mut Cursor::new(&b"$-1\r\n"[..])).unwrap(), RespValue::Null);
    }

    #[test]
    fn parses_redis_url_variants() {
        let cfg1 = RedisEndpointConfig::parse_url("redis://:s3cr3t@127.0.0.1:6379/2").unwrap();
        assert_eq!((cfg1.addr.as_str(), cfg1.username, cfg1.password.as_deref(), cfg1.db), ("127.0.0.1:6379", None, Some("s3cr3t"), Some(2)));
        let cfg2 = RedisEndpointConfig::parse_url("redis://alice:pw@redis.local").unwrap();
        assert_eq!((cfg2.addr.as_str(), cfg2.username.as_deref(), cfg2.password.as_deref(), cfg2.db), ("redis.local:6379", Some("alice"), Some("pw"), None));
        let cfg3 = RedisEndpointConfig::parse_url("127.0.0.1:6380").unwrap();
        assert_eq!((cfg3.addr.as_str(), cfg3.password), ("127.0.0.1:6380", None));
    }
}
