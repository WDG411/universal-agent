//! Production network protocol adapters built strictly on the Rust standard library
//! (`std::net::TcpStream`, zero external crates).
//!
//! Provides:
//! - [`TcpRedisStreamBackend`]: RESP2 client implementing [`RedisStreamBackend`] (`AUTH`, `PING`, `XADD`, `XREAD`, `XTRIM`)
//! - [`HttpMinioClient`]: HTTP/1.1 client implementing [`MinioClient`] (`GET /minio/health/live`, `DELETE /<bucket>/<key>`)
//! - [`HttpMilvusClient`]: HTTP/1.1 client implementing [`MilvusClient`] (`GET /healthz`, `POST /v2/vectordb/entities/delete`)
//! - [`HttpDependencyProbe`]: Live readiness probe for PostgreSQL, Redis, MinIO, Milvus, and RabbitMQ wired into `/health/ready`

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::config::GatewayConfig;
use crate::json::{json_string, parse_json};
use crate::mq::{MilvusClient, MinioClient};
use crate::streams::{EventKind, RedisStreamBackend, StreamError, StreamEvent, StreamId};

/// Default connect, read, and write timeout for middleware network calls.
pub const DEFAULT_IO_TIMEOUT: Duration = Duration::from_secs(3);

/// PostgreSQL SSLRequest startup probe packet (length = 8, code = 80877103).
const POSTGRES_SSL_REQUEST: [u8; 8] = [0x00, 0x00, 0x00, 0x08, 0x04, 0xd2, 0x16, 0x2f];

// ============================================================================
// Common TCP & HTTP/1.1 helpers (pure std)
// ============================================================================

/// Open a TCP connection to `addr` with connect, read, and write timeouts applied.
pub fn connect_with_timeout(addr: &str, timeout: Duration) -> Result<TcpStream, String> {
    let mut addrs = addr
        .to_socket_addrs()
        .map_err(|e| format!("resolve '{}' failed: {}", addr, e))?;
    let mut last_err: Option<String> = None;
    for sock in &mut addrs {
        match TcpStream::connect_timeout(&sock, timeout) {
            Ok(stream) => {
                stream
                    .set_read_timeout(Some(timeout))
                    .map_err(|e| format!("set read timeout failed: {}", e))?;
                stream
                    .set_write_timeout(Some(timeout))
                    .map_err(|e| format!("set write timeout failed: {}", e))?;
                return Ok(stream);
            }
            Err(e) => {
                last_err = Some(format!("connect '{}' failed: {}", sock, e));
            }
        }
    }
    Err(last_err.unwrap_or_else(|| format!("no socket addresses resolved for '{}'", addr)))
}

/// Minimal binary-safe HTTP/1.1 response returned by the pure-std client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimpleHttpBytesResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

/// Minimal HTTP/1.1 response returned by the pure-std client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimpleHttpResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

/// Parse an HTTP endpoint (`http://host:port[/prefix]` or `host:port`) into
/// `(socket_addr, host_header, base_path)`.
pub fn parse_http_endpoint(raw: &str, default_port: u16) -> Result<(String, String, String), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty HTTP endpoint".to_string());
    }
    if trimmed.starts_with("https://") {
        return Err(format!(
            "HTTPS endpoint '{}' is not supported by pure-std plaintext adapter; use internal HTTP endpoint",
            trimmed
        ));
    }
    let without_scheme = trimmed.strip_prefix("http://").unwrap_or(trimmed);
    let (authority, base_path) = match without_scheme.find('/') {
        Some(idx) => (&without_scheme[..idx], without_scheme[idx..].trim_end_matches('/')),
        None => (without_scheme, ""),
    };
    if authority.is_empty() {
        return Err(format!("invalid HTTP endpoint '{}'", raw));
    }
    let socket_addr = if authority.contains(':') {
        authority.to_string()
    } else {
        format!("{}:{}", authority, default_port)
    };
    Ok((socket_addr, authority.to_string(), base_path.to_string()))
}

/// Execute a single HTTP/1.1 request over a fresh TCP connection with timeouts,
/// returning raw response bytes without UTF-8 lossy conversion.
pub fn http_request_bytes(
    endpoint: &str,
    default_port: u16,
    method: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<SimpleHttpBytesResponse, String> {
    use std::fmt::Write as _;

    let (socket_addr, host_header, base_path) = parse_http_endpoint(endpoint, default_port)?;
    let full_path = if path.starts_with('/') {
        format!("{}{}", base_path, path)
    } else {
        format!("{}/{}", base_path, path)
    };

    let mut stream = connect_with_timeout(&socket_addr, timeout)?;

    let mut req_buf = String::with_capacity(256);
    let _ = write!(
        req_buf,
        "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n",
        method, full_path, host_header
    );
    for (k, v) in extra_headers {
        let _ = write!(req_buf, "{}: {}\r\n", k, v);
    }
    if let Some(payload) = body {
        let _ = write!(req_buf, "Content-Length: {}\r\n", payload.len());
    }
    req_buf.push_str("\r\n");

    stream
        .write_all(req_buf.as_bytes())
        .map_err(|e| format!("http write headers failed: {}", e))?;
    if let Some(payload) = body {
        stream
            .write_all(payload)
            .map_err(|e| format!("http write body failed: {}", e))?;
    }
    stream
        .flush()
        .map_err(|e| format!("http flush failed: {}", e))?;

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    let n = reader
        .read_line(&mut status_line)
        .map_err(|e| format!("http read status line failed: {}", e))?;
    if n == 0 {
        return Err("http server closed connection without response".to_string());
    }
    let mut parts = status_line.split_whitespace();
    let _http_ver = parts
        .next()
        .ok_or_else(|| format!("malformed HTTP status line: '{}'", status_line.trim()))?;
    let status_str = parts
        .next()
        .ok_or_else(|| format!("missing HTTP status code in '{}'", status_line.trim()))?;
    let status = status_str
        .parse::<u16>()
        .map_err(|_| format!("invalid HTTP status code: '{}'", status_str))?;

    let mut headers = BTreeMap::new();
    loop {
        let mut line = String::new();
        let bytes = reader
            .read_line(&mut line)
            .map_err(|e| format!("http read header failed: {}", e))?;
        if bytes == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let body_bytes = if headers
        .get("transfer-encoding")
        .map(|v| v.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false)
    {
        read_chunked_body(&mut reader)?
    } else if let Some(cl) = headers.get("content-length") {
        let len = cl
            .parse::<usize>()
            .map_err(|_| format!("invalid Content-Length '{}'", cl))?;
        let mut buf = vec![0u8; len];
        if len > 0 {
            reader
                .read_exact(&mut buf)
                .map_err(|e| format!("http read body failed: {}", e))?;
        }
        buf
    } else if status == 204 || status == 304 {
        Vec::new()
    } else {
        let mut buf = Vec::new();
        let _ = reader.read_to_end(&mut buf);
        buf
    };

    Ok(SimpleHttpBytesResponse {
        status,
        headers,
        body: body_bytes,
    })
}

/// Execute a single HTTP/1.1 request over a fresh TCP connection with timeouts.
pub fn http_request(
    endpoint: &str,
    default_port: u16,
    method: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<SimpleHttpResponse, String> {
    let resp = http_request_bytes(
        endpoint,
        default_port,
        method,
        path,
        extra_headers,
        body,
        timeout,
    )?;
    Ok(SimpleHttpResponse {
        status: resp.status,
        headers: resp.headers,
        body: String::from_utf8_lossy(&resp.body).into_owned(),
    })
}

fn read_chunked_body<R: BufRead>(reader: &mut R) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let mut size_line = String::new();
        let n = reader
            .read_line(&mut size_line)
            .map_err(|e| format!("chunked read size failed: {}", e))?;
        if n == 0 {
            break;
        }
        let hex_part = size_line
            .trim()
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let chunk_len = usize::from_str_radix(hex_part, 16)
            .map_err(|_| format!("invalid chunk size '{}'", hex_part))?;
        if chunk_len == 0 {
            let mut trailer = String::new();
            let _ = reader.read_line(&mut trailer);
            break;
        }
        let mut chunk = vec![0u8; chunk_len];
        reader
            .read_exact(&mut chunk)
            .map_err(|e| format!("chunked read payload failed: {}", e))?;
        out.extend_from_slice(&chunk);
        let mut crlf = [0u8; 2];
        reader
            .read_exact(&mut crlf)
            .map_err(|e| format!("chunked read CRLF failed: {}", e))?;
    }
    Ok(out)
}

// ============================================================================
// RESP2 Codec & TcpRedisStreamBackend
// ============================================================================

/// RESP2 protocol value representation.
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

/// Encode a Redis command array into RESP2 wire bytes.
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

/// Decode a single RESP2 frame from a buffered reader.
pub fn decode_resp<R: BufRead>(reader: &mut R) -> Result<RespValue, String> {
    let line = read_resp_line(reader)?;
    let (prefix, rest) = line
        .split_first()
        .ok_or_else(|| "empty RESP2 frame".to_string())?;
    let payload = std::str::from_utf8(rest)
        .map_err(|e| format!("invalid UTF-8 in RESP2 header: {}", e))?;

    match *prefix {
        b'+' => Ok(RespValue::SimpleString(payload.to_string())),
        b'-' => Ok(RespValue::Error(payload.to_string())),
        b':' => {
            let v = payload
                .parse::<i64>()
                .map_err(|_| format!("invalid RESP2 integer: '{}'", payload))?;
            Ok(RespValue::Integer(v))
        }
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
                    .map_err(|e| format!("RESP2 bulk read failed: {}", e))?;
            }
            let mut crlf = [0u8; 2];
            reader
                .read_exact(&mut crlf)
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
                items.push(decode_resp(reader)?);
            }
            Ok(RespValue::Array(items))
        }
        other => Err(format!("unknown RESP2 type byte: 0x{:02x}", other)),
    }
}

fn read_resp_line<R: BufRead>(reader: &mut R) -> Result<Vec<u8>, String> {
    let mut line = Vec::new();
    let n = reader
        .read_until(b'\n', &mut line)
        .map_err(|e| format!("RESP2 read failed: {}", e))?;
    if n == 0 {
        return Err("unexpected EOF while reading RESP2 frame".to_string());
    }
    if line.ends_with(b"\r\n") {
        line.truncate(line.len() - 2);
    } else if line.ends_with(b"\n") {
        line.truncate(line.len() - 1);
    }
    Ok(line)
}

/// Parsed Redis TCP endpoint configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedisEndpointConfig {
    pub addr: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub db: Option<u32>,
    pub timeout: Duration,
}

impl RedisEndpointConfig {
    /// Parse `redis://[[user]:pass@]host[:port][/db]` or bare `host:port`.
    pub fn parse_url(url: &str) -> Result<Self, String> {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            return Err("empty REDIS_URL".to_string());
        }
        if trimmed.starts_with("rediss://") {
            return Err(
                "TLS rediss:// is not supported by pure-std TCP adapter; use internal redis://"
                    .to_string(),
            );
        }
        let body = trimmed.strip_prefix("redis://").unwrap_or(trimmed);

        let (auth_part, host_and_db) = match body.rsplit_once('@') {
            Some((auth, rest)) => (Some(auth), rest),
            None => (None, body),
        };

        let (username, password) = match auth_part {
            Some(auth) => match auth.split_once(':') {
                Some((u, p)) => {
                    let user = if u.is_empty() {
                        None
                    } else {
                        Some(u.to_string())
                    };
                    let pass = if p.is_empty() {
                        None
                    } else {
                        Some(p.to_string())
                    };
                    (user, pass)
                }
                None => {
                    if auth.is_empty() {
                        (None, None)
                    } else {
                        (None, Some(auth.to_string()))
                    }
                }
            },
            None => (None, None),
        };

        let (host_port, db) = match host_and_db.split_once('/') {
            Some((hp, db_str)) => {
                let db_clean = db_str.trim();
                let parsed_db = if db_clean.is_empty() {
                    None
                } else {
                    Some(
                        db_clean
                            .parse::<u32>()
                            .map_err(|_| format!("invalid Redis DB index '{}'", db_clean))?,
                    )
                };
                (hp, parsed_db)
            }
            None => (host_and_db, None),
        };

        if host_port.is_empty() {
            return Err(format!("missing host in REDIS_URL '{}'", url));
        }
        let addr = if host_port.contains(':') {
            host_port.to_string()
        } else {
            format!("{}:6379", host_port)
        };

        Ok(Self {
            addr,
            username,
            password,
            db,
            timeout: DEFAULT_IO_TIMEOUT,
        })
    }
}

/// Production Redis Streams backend speaking native RESP2 over `std::net::TcpStream`.
#[derive(Debug, Clone)]
pub struct TcpRedisStreamBackend {
    config: RedisEndpointConfig,
}

impl TcpRedisStreamBackend {
    pub fn from_url(url: &str) -> Result<Self, String> {
        let config = RedisEndpointConfig::parse_url(url)?;
        Ok(Self { config })
    }

    pub fn new(addr: impl Into<String>, password: Option<String>, timeout: Duration) -> Self {
        Self {
            config: RedisEndpointConfig {
                addr: addr.into(),
                username: None,
                password,
                db: None,
                timeout,
            },
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.config.timeout = timeout;
        self
    }

    fn execute_command(&self, args: &[&str]) -> Result<RespValue, String> {
        let mut stream = connect_with_timeout(&self.config.addr, self.config.timeout)?;
        let mut reader = BufReader::new(
            stream
                .try_clone()
                .map_err(|e| format!("redis stream clone failed: {}", e))?,
        );

        if let Some(ref password) = self.config.password {
            let auth_cmd = match self.config.username {
                Some(ref user) => encode_resp_command(&["AUTH", user.as_str(), password.as_str()]),
                None => encode_resp_command(&["AUTH", password.as_str()]),
            };
            stream
                .write_all(&auth_cmd)
                .map_err(|e| format!("redis AUTH write failed: {}", e))?;
            stream
                .flush()
                .map_err(|e| format!("redis AUTH flush failed: {}", e))?;
            if let RespValue::Error(err) = decode_resp(&mut reader)? {
                return Err(format!("redis AUTH error: {}", err));
            }
        }

        if let Some(db) = self.config.db {
            if db > 0 {
                let db_str = db.to_string();
                let select_cmd = encode_resp_command(&["SELECT", &db_str]);
                stream
                    .write_all(&select_cmd)
                    .map_err(|e| format!("redis SELECT write failed: {}", e))?;
                stream
                    .flush()
                    .map_err(|e| format!("redis SELECT flush failed: {}", e))?;
                if let RespValue::Error(err) = decode_resp(&mut reader)? {
                    return Err(format!("redis SELECT error: {}", err));
                }
            }
        }

        let cmd = encode_resp_command(args);
        stream
            .write_all(&cmd)
            .map_err(|e| format!("redis command write failed: {}", e))?;
        stream
            .flush()
            .map_err(|e| format!("redis command flush failed: {}", e))?;

        decode_resp(&mut reader)
    }

    /// Execute `XREAD [COUNT <count>] STREAMS <stream_key> <last_event_id_or_0-0>`
    /// for `Last-Event-ID` reconnect replay.
    pub fn xread(
        &self,
        stream_key: &str,
        last_event_id: Option<&str>,
        count: usize,
    ) -> Result<Vec<StreamEvent>, StreamError> {
        let start_id = match last_event_id {
            Some(raw) if !raw.trim().is_empty() => StreamId::parse(raw)?.to_string(),
            _ => "0-0".to_string(),
        };
        let count_str = count.to_string();
        let resp = if count > 0 {
            self.execute_command(&[
                "XREAD",
                "COUNT",
                &count_str,
                "STREAMS",
                stream_key,
                &start_id,
            ])
        } else {
            self.execute_command(&["XREAD", "STREAMS", stream_key, &start_id])
        }
        .map_err(StreamError::BackendUnavailable)?;

        parse_xread_response(stream_key, resp)
    }
}

fn parse_event_kind(raw: &str) -> EventKind {
    match raw {
        "chat_delta" => EventKind::ChatDelta,
        "chat_done" => EventKind::ChatDone,
        "compliance_violation" => EventKind::ComplianceViolation,
        "android_release" => EventKind::AndroidRelease,
        "config_refresh" => EventKind::ConfigRefresh,
        _ => EventKind::ChatDelta,
    }
}

fn parse_xread_response(
    default_stream_key: &str,
    resp: RespValue,
) -> Result<Vec<StreamEvent>, StreamError> {
    match resp {
        RespValue::Null => Ok(Vec::new()),
        RespValue::Error(e) => Err(StreamError::BackendUnavailable(format!(
            "XREAD error: {}",
            e
        ))),
        RespValue::Array(streams) => {
            let mut out = Vec::new();
            for stream_item in streams {
                let pair = match stream_item {
                    RespValue::Array(v) if v.len() == 2 => v,
                    _ => continue,
                };
                let key = pair[0]
                    .as_str()
                    .unwrap_or(default_stream_key)
                    .to_string();
                let entries = match &pair[1] {
                    RespValue::Array(v) => v,
                    _ => continue,
                };
                for entry in entries {
                    let entry_pair = match entry {
                        RespValue::Array(v) if v.len() == 2 => v,
                        _ => continue,
                    };
                    let id_str = entry_pair[0].as_str().ok_or_else(|| {
                        StreamError::BackendUnavailable("XREAD entry missing id".to_string())
                    })?;
                    let id = StreamId::parse(id_str)?;
                    let fields = match &entry_pair[1] {
                        RespValue::Array(v) => v,
                        _ => continue,
                    };

                    let mut event_kind = EventKind::ChatDelta;
                    let mut data_json = String::new();
                    let mut idx = 0usize;
                    while idx + 1 < fields.len() {
                        let k = fields[idx].as_str().unwrap_or("");
                        let v = fields[idx + 1].as_str().unwrap_or("");
                        if k == "event" {
                            event_kind = parse_event_kind(v);
                        } else if k == "data" {
                            data_json = v.to_string();
                        }
                        idx += 2;
                    }
                    out.push(StreamEvent {
                        id,
                        stream_key: key.clone(),
                        event: event_kind,
                        data_json,
                    });
                }
            }
            Ok(out)
        }
        other => Err(StreamError::BackendUnavailable(format!(
            "unexpected XREAD response: {:?}",
            other
        ))),
    }
}

impl RedisStreamBackend for TcpRedisStreamBackend {
    fn xadd(
        &self,
        stream_key: &str,
        event: EventKind,
        data_json: String,
    ) -> Result<StreamEvent, StreamError> {
        let resp = self
            .execute_command(&[
                "XADD",
                stream_key,
                "*",
                "event",
                event.as_str(),
                "data",
                &data_json,
            ])
            .map_err(StreamError::BackendUnavailable)?;

        match resp {
            RespValue::Error(e) => Err(StreamError::BackendUnavailable(format!(
                "XADD error: {}",
                e
            ))),
            val => {
                let id_str = val.as_str().ok_or_else(|| {
                    StreamError::BackendUnavailable(format!("unexpected XADD reply: {:?}", val))
                })?;
                let id = StreamId::parse(id_str)?;
                Ok(StreamEvent {
                    id,
                    stream_key: stream_key.to_string(),
                    event,
                    data_json,
                })
            }
        }
    }

    fn xrange_after(
        &self,
        stream_key: &str,
        after_id: Option<StreamId>,
        limit: usize,
    ) -> Result<Vec<StreamEvent>, StreamError> {
        let cursor = after_id.map(|id| id.to_string());
        self.xread(stream_key, cursor.as_deref(), limit)
    }

    fn xtrim(&self, stream_key: &str, max_len: usize) -> Result<usize, StreamError> {
        let max_len_str = max_len.to_string();
        let resp = self
            .execute_command(&["XTRIM", stream_key, "MAXLEN", "~", &max_len_str])
            .map_err(StreamError::BackendUnavailable)?;
        match resp {
            RespValue::Integer(n) if n >= 0 => Ok(n as usize),
            RespValue::Error(e) => Err(StreamError::BackendUnavailable(format!(
                "XTRIM error: {}",
                e
            ))),
            other => Err(StreamError::BackendUnavailable(format!(
                "unexpected XTRIM reply: {:?}",
                other
            ))),
        }
    }

    fn ping(&self) -> Result<(), String> {
        let resp = self.execute_command(&["PING"])?;
        match resp {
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

// ============================================================================
// HttpMinioClient (implements MinioClient)
// ============================================================================

/// Production MinIO HTTP/1.1 client for health checks and object deletion.
#[derive(Debug, Clone)]
pub struct HttpMinioClient {
    endpoint: String,
    access_key: Option<String>,
    secret_key: Option<String>,
    timeout: Duration,
}

impl HttpMinioClient {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            access_key: None,
            secret_key: None,
            timeout: DEFAULT_IO_TIMEOUT,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_credentials(
        mut self,
        access_key: Option<String>,
        secret_key: Option<String>,
    ) -> Self {
        self.access_key = access_key;
        self.secret_key = secret_key;
        self
    }
}

impl MinioClient for HttpMinioClient {
    fn delete_objects(&self, bucket: &str, keys: &[String]) -> Result<usize, String> {
        if keys.is_empty() {
            return Ok(0);
        }
        let bucket_clean = bucket.trim_matches('/');
        if bucket_clean.is_empty() {
            return Err("minio bucket name cannot be empty".to_string());
        }

        let mut extra_headers: Vec<(&str, &str)> = Vec::new();
        if let Some(ref ak) = self.access_key {
            extra_headers.push(("X-Minio-Access-Key", ak.as_str()));
        }

        let mut deleted = 0usize;
        for key in keys {
            let key_clean = key.trim_start_matches('/');
            let path = format!("/{}/{}", bucket_clean, key_clean);
            let resp = http_request(
                &self.endpoint,
                9000,
                "DELETE",
                &path,
                &extra_headers,
                None,
                self.timeout,
            )?;
            if (200..=299).contains(&resp.status) {
                deleted += 1;
            } else if resp.status == 404 {
                // Object already removed; treat as idempotent cleanup.
                continue;
            } else {
                return Err(format!(
                    "minio DELETE {} failed with HTTP {}: {}",
                    path,
                    resp.status,
                    resp.body.trim()
                ));
            }
        }
        Ok(deleted)
    }

    fn health_check(&self) -> Result<(), String> {
        let resp = http_request(
            &self.endpoint,
            9000,
            "GET",
            "/minio/health/live",
            &[],
            None,
            self.timeout,
        )?;
        if (200..=299).contains(&resp.status) {
            Ok(())
        } else {
            Err(format!("minio /minio/health/live returned HTTP {}", resp.status))
        }
    }
}

// ============================================================================
// HttpMilvusClient (implements MilvusClient)
// ============================================================================

/// Production Milvus HTTP/1.1 client for health checks and vector entity deletion.
#[derive(Debug, Clone)]
pub struct HttpMilvusClient {
    endpoint: String,
    health_endpoint: Option<String>,
    token: Option<String>,
    timeout: Duration,
}

impl HttpMilvusClient {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            health_endpoint: None,
            token: None,
            timeout: DEFAULT_IO_TIMEOUT,
        }
    }

    pub fn with_health_endpoint(mut self, health_endpoint: impl Into<String>) -> Self {
        self.health_endpoint = Some(health_endpoint.into());
        self
    }

    pub fn with_token(mut self, token: Option<String>) -> Self {
        self.token = token;
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

impl MilvusClient for HttpMilvusClient {
    fn delete_entities(&self, collection: &str, ids: &[String]) -> Result<usize, String> {
        if ids.is_empty() {
            return Ok(0);
        }
        if collection.trim().is_empty() {
            return Err("milvus collection name cannot be empty".to_string());
        }

        let mut id_list = String::from("[");
        for (idx, id) in ids.iter().enumerate() {
            if idx > 0 {
                id_list.push(',');
            }
            id_list.push_str(&json_string(id));
        }
        id_list.push(']');
        let filter = format!("id in {}", id_list);
        let payload = format!(
            r#"{{"collectionName":{},"filter":{}}}"#,
            json_string(collection),
            json_string(&filter),
        );

        let auth_header_val = self.token.as_ref().map(|t| format!("Bearer {}", t));
        let mut headers: Vec<(&str, &str)> = vec![("Content-Type", "application/json")];
        if let Some(ref auth) = auth_header_val {
            headers.push(("Authorization", auth.as_str()));
        }

        let resp = http_request(
            &self.endpoint,
            19530,
            "POST",
            "/v2/vectordb/entities/delete",
            &headers,
            Some(payload.as_bytes()),
            self.timeout,
        )?;
        if !(200..=299).contains(&resp.status) {
            return Err(format!(
                "milvus delete_entities returned HTTP {}: {}",
                resp.status,
                resp.body.trim()
            ));
        }

        if let Ok(json) = parse_json(&resp.body) {
            if let Some(code) = json.get_u64("code") {
                if code != 0 {
                    let msg = json.get_str("message").unwrap_or("unknown milvus error");
                    return Err(format!("milvus API error code {}: {}", code, msg));
                }
            }
            if let Some(data) = json.get("data") {
                if let Some(cnt) = data.get_u64("deleteCount") {
                    return Ok(cnt as usize);
                }
            }
        }
        Ok(ids.len())
    }

    fn health_check(&self) -> Result<(), String> {
        let target = self
            .health_endpoint
            .as_deref()
            .unwrap_or(self.endpoint.as_str());
        let resp = http_request(target, 9091, "GET", "/healthz", &[], None, self.timeout)?;
        if (200..=299).contains(&resp.status) {
            Ok(())
        } else {
            Err(format!("milvus /healthz returned HTTP {}", resp.status))
        }
    }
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

/// Live network readiness probe for `/health/ready`:
/// - `postgres`: TCP connect + PostgreSQL SSLRequest startup probe packet
/// - `redis`: RESP2 `PING` (with `AUTH` when credentials are present in `REDIS_URL`)
/// - `minio`: HTTP `GET /minio/health/live`
/// - `milvus`: HTTP `GET /healthz`
/// - `rabbitmq`: TCP connect probe
#[derive(Debug, Clone)]
pub struct HttpDependencyProbe {
    pub postgres_addr: Option<String>,
    pub redis_url: Option<String>,
    pub minio_endpoint: Option<String>,
    pub milvus_endpoint: Option<String>,
    pub rabbitmq_addr: Option<String>,
    pub timeout: Duration,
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
        }
    }

    /// Build a live probe from [`GatewayConfig`] when at least one production endpoint is configured.
    pub fn from_config(config: &GatewayConfig) -> Option<Self> {
        if config.postgres_addr.is_none()
            && config.redis_url.is_none()
            && config.minio_endpoint.is_none()
            && config.milvus_endpoint.is_none()
            && config.rabbitmq_addr.is_none()
        {
            return None;
        }
        Some(Self::new(
            config.postgres_addr.clone(),
            config.redis_url.clone(),
            config.minio_endpoint.clone(),
            config.milvus_endpoint.clone(),
            config.rabbitmq_addr.clone(),
        ))
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Probe PostgreSQL via TCP connect + SSLRequest startup packet (`S` / `N` response).
    pub fn probe_postgres(&self) -> Result<(), String> {
        let addr = match self.postgres_addr {
            Some(ref a) => a.as_str(),
            None => return Ok(()),
        };
        let mut stream = connect_with_timeout(addr, self.timeout)?;
        stream
            .write_all(&POSTGRES_SSL_REQUEST)
            .map_err(|e| format!("postgres startup probe write failed: {}", e))?;
        stream
            .flush()
            .map_err(|e| format!("postgres startup probe flush failed: {}", e))?;
        let mut reply = [0u8; 1];
        match stream.read(&mut reply) {
            Ok(1) if reply[0] == b'S' || reply[0] == b'N' => Ok(()),
            Ok(1) => Err(format!(
                "postgres startup probe unexpected response byte: 0x{:02x}",
                reply[0]
            )),
            Ok(0) => Err("postgres closed connection during startup probe".to_string()),
            Ok(_) => Ok(()),
            Err(e) => Err(format!("postgres startup probe read failed: {}", e)),
        }
    }

    /// Probe Redis via RESP2 `PING` (with `AUTH` when configured).
    pub fn probe_redis(&self) -> Result<(), String> {
        let url = match self.redis_url {
            Some(ref u) => u.as_str(),
            None => return Ok(()),
        };
        let client = TcpRedisStreamBackend::from_url(url)?.with_timeout(self.timeout);
        client.ping()
    }

    /// Probe MinIO via HTTP `GET /minio/health/live`.
    pub fn probe_minio(&self) -> Result<(), String> {
        let ep = match self.minio_endpoint {
            Some(ref e) => e.as_str(),
            None => return Ok(()),
        };
        HttpMinioClient::new(ep)
            .with_timeout(self.timeout)
            .health_check()
    }

    /// Probe Milvus via HTTP `GET /healthz`.
    pub fn probe_milvus(&self) -> Result<(), String> {
        let ep = match self.milvus_endpoint {
            Some(ref e) => e.as_str(),
            None => return Ok(()),
        };
        HttpMilvusClient::new(ep)
            .with_timeout(self.timeout)
            .health_check()
    }

    /// Probe RabbitMQ via TCP connect check.
    pub fn probe_rabbitmq(&self) -> Result<(), String> {
        let addr = match self.rabbitmq_addr {
            Some(ref a) => a.as_str(),
            None => return Ok(()),
        };
        let _stream = connect_with_timeout(addr, self.timeout)?;
        Ok(())
    }

    /// Execute all 5 dependency checks and return a structured report.
    pub fn check_all(&self) -> DependencyProbeReport {
        DependencyProbeReport {
            postgres: self.probe_postgres(),
            redis: self.probe_redis(),
            minio: self.probe_minio(),
            milvus: self.probe_milvus(),
            rabbitmq: self.probe_rabbitmq(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn resp2_encode_and_decode_roundtrip() {
        let encoded = encode_resp_command(&["XADD", "stream:chat:1", "*", "event", "chat_delta"]);
        assert_eq!(
            String::from_utf8(encoded).unwrap(),
            "*5\r\n$4\r\nXADD\r\n$13\r\nstream:chat:1\r\n$1\r\n*\r\n$5\r\nevent\r\n$10\r\nchat_delta\r\n"
        );

        let raw = b"*2\r\n+PONG\r\n:42\r\n";
        let mut cursor = Cursor::new(&raw[..]);
        let val = decode_resp(&mut cursor).unwrap();
        assert_eq!(
            val,
            RespValue::Array(vec![
                RespValue::SimpleString("PONG".to_string()),
                RespValue::Integer(42),
            ])
        );

        let null_bulk = b"$-1\r\n";
        let mut cursor_null = Cursor::new(&null_bulk[..]);
        assert_eq!(decode_resp(&mut cursor_null).unwrap(), RespValue::Null);
    }

    #[test]
    fn parses_redis_url_variants() {
        let cfg1 = RedisEndpointConfig::parse_url("redis://:s3cr3t@127.0.0.1:6379/2").unwrap();
        assert_eq!(cfg1.addr, "127.0.0.1:6379");
        assert_eq!(cfg1.username, None);
        assert_eq!(cfg1.password.as_deref(), Some("s3cr3t"));
        assert_eq!(cfg1.db, Some(2));

        let cfg2 = RedisEndpointConfig::parse_url("redis://alice:pw@redis.local").unwrap();
        assert_eq!(cfg2.addr, "redis.local:6379");
        assert_eq!(cfg2.username.as_deref(), Some("alice"));
        assert_eq!(cfg2.password.as_deref(), Some("pw"));
        assert_eq!(cfg2.db, None);

        let cfg3 = RedisEndpointConfig::parse_url("127.0.0.1:6380").unwrap();
        assert_eq!(cfg3.addr, "127.0.0.1:6380");
        assert_eq!(cfg3.password, None);
    }
}
