//! Pooled `reqwest::blocking::Client` HTTP/HTTPS client for `ai-runtime`.
//!
//! Uses a process-wide connection-pooled `reqwest::blocking::Client` (`OnceLock`, keep-alive,
//! `rustls-tls`) supporting `http://` and `https://`, buffered requests, line-by-line SSE
//! streaming (`BufReader::new(resp).lines()`), and binary PCM chunk streaming honoring
//! `Arc<AtomicBool>` cancellation.

use std::error::Error;
use std::fmt;
use std::io::{self, BufRead, BufReader, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// HTTP methods supported by `HttpClient`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Post,
    Put,
}

impl HttpMethod {
    pub fn as_str(&self) -> &'static str {
        match self {
            HttpMethod::Get => "GET",
            HttpMethod::Post => "POST",
            HttpMethod::Put => "PUT",
        }
    }

    fn to_reqwest(self) -> reqwest::Method {
        match self {
            HttpMethod::Get => reqwest::Method::GET,
            HttpMethod::Post => reqwest::Method::POST,
            HttpMethod::Put => reqwest::Method::PUT,
        }
    }
}

/// Configuration for `HttpClient` timeouts and streaming buffer sizes.
#[derive(Debug, Clone, Copy)]
pub struct HttpClientConfig {
    pub connect_timeout: Duration,
    pub read_timeout: Duration,
    pub write_timeout: Duration,
    pub max_response_bytes: usize,
}

impl Default for HttpClientConfig {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(5),
            read_timeout: Duration::from_secs(30),
            write_timeout: Duration::from_secs(10),
            max_response_bytes: 32 * 1024 * 1024,
        }
    }
}

/// Errors produced by `HttpClient`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpError {
    InvalidUrl(String),
    UnsupportedScheme(String),
    Io(String),
    Protocol(String),
    HttpStatus { status: u16, body: String },
    Cancelled,
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HttpError::InvalidUrl(msg) => write!(f, "invalid URL: {}", msg),
            HttpError::UnsupportedScheme(s) => write!(f, "unsupported URL scheme: {}", s),
            HttpError::Io(msg) => write!(f, "HTTP I/O error: {}", msg),
            HttpError::Protocol(msg) => write!(f, "HTTP protocol error: {}", msg),
            HttpError::HttpStatus { status, body } => write!(f, "HTTP status {}: {}", status, body),
            HttpError::Cancelled => write!(f, "HTTP request cancelled"),
        }
    }
}

impl Error for HttpError {}

/// Outgoing HTTP/HTTPS request.
#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: HttpMethod,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpRequest {
    pub fn new(method: HttpMethod, url: impl Into<String>) -> Self {
        Self { method, url: url.into(), headers: Vec::new(), body: Vec::new() }
    }

    pub fn get(url: impl Into<String>) -> Self {
        Self::new(HttpMethod::Get, url)
    }

    pub fn post(url: impl Into<String>, body: Vec<u8>) -> Self {
        Self { method: HttpMethod::Post, url: url.into(), headers: Vec::new(), body }
    }

    pub fn put(url: impl Into<String>, body: Vec<u8>) -> Self {
        Self { method: HttpMethod::Put, url: url.into(), headers: Vec::new(), body }
    }

    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn with_body(mut self, body: Vec<u8>) -> Self {
        self.body = body;
        self
    }
}

/// Complete buffered HTTP response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn body_text_lossy(&self) -> String {
        String::from_utf8_lossy(&self.body).to_string()
    }
}

/// Summary returned after streaming binary chunks (e.g., PCM audio).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamSummary {
    pub status: u16,
    pub total_bytes: usize,
    pub chunks_emitted: usize,
}

/// Parsed HTTP URL components.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    pub host: String,
    pub port: u16,
    pub path_and_query: String,
}

impl ParsedUrl {
    pub fn parse(raw: &str) -> Result<Self, HttpError> {
        let trimmed = raw.trim();
        let rest = if let Some(after) = trimmed.strip_prefix("http://") {
            after
        } else if trimmed.starts_with("https://") {
            return Err(HttpError::UnsupportedScheme(String::from(
                "https:// is not supported by ParsedUrl::parse; use HttpClient directly for HTTPS",
            )));
        } else if let Some(idx) = trimmed.find("://") {
            return Err(HttpError::UnsupportedScheme(trimmed[..idx].to_string()));
        } else {
            return Err(HttpError::InvalidUrl(format!("missing http:// scheme in '{}'", raw)));
        };

        let (authority, path_and_query) = match rest.find('/') {
            Some(idx) => (&rest[..idx], rest[idx..].to_string()),
            None => match rest.find('?') {
                Some(qidx) => (&rest[..qidx], format!("/{}", &rest[qidx..])),
                None => (rest, String::from("/")),
            },
        };
        if authority.is_empty() {
            return Err(HttpError::InvalidUrl(format!("empty host in '{}'", raw)));
        }

        let (host, port) = if authority.starts_with('[') {
            let close = authority
                .find(']')
                .ok_or_else(|| HttpError::InvalidUrl(format!("unclosed IPv6 literal in '{}'", raw)))?;
            let h = authority[1..close].to_string();
            let tail = &authority[close + 1..];
            let p = if tail.is_empty() {
                80
            } else if let Some(ps) = tail.strip_prefix(':') {
                ps.parse::<u16>()
                    .map_err(|_| HttpError::InvalidUrl(format!("invalid port '{}' in '{}'", ps, raw)))?
            } else {
                return Err(HttpError::InvalidUrl(format!(
                    "unexpected authority suffix '{}' in '{}'",
                    tail, raw
                )));
            };
            (h, p)
        } else if let Some(colon) = authority.rfind(':') {
            let h = authority[..colon].to_string();
            let ps = &authority[colon + 1..];
            let p = ps
                .parse::<u16>()
                .map_err(|_| HttpError::InvalidUrl(format!("invalid port '{}' in '{}'", ps, raw)))?;
            (h, p)
        } else {
            (authority.to_string(), 80)
        };

        if host.is_empty() {
            return Err(HttpError::InvalidUrl(format!("empty host in '{}'", raw)));
        }
        Ok(Self { host, port, path_and_query })
    }

    pub fn host_header(&self) -> String {
        if self.port == 80 {
            self.host.clone()
        } else if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

/// Process-wide connection-pooled `reqwest::blocking::Client` supporting HTTP & HTTPS (`rustls-tls`).
fn shared_reqwest_client() -> Result<&'static reqwest::blocking::Client, HttpError> {
    static CLIENT: OnceLock<Result<reqwest::blocking::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::blocking::Client::builder()
                .pool_max_idle_per_host(16)
                .pool_idle_timeout(Duration::from_secs(90))
                .tcp_keepalive(Duration::from_secs(60))
                .connect_timeout(Duration::from_secs(10))
                .build()
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| HttpError::Io(format!("init reqwest client: {}", e)))
}

/// Pooled HTTP/HTTPS client backed by `reqwest::blocking::Client`.
#[derive(Debug, Clone)]
pub struct HttpClient {
    config: HttpClientConfig,
}

impl HttpClient {
    pub fn new(config: HttpClientConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> HttpClientConfig {
        self.config
    }

    /// Executes an HTTP/HTTPS request and buffers the full decoded response body.
    pub fn send(
        &self,
        request: &HttpRequest,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> Result<HttpResponse, HttpError> {
        check_cancel(cancel)?;
        let mut resp = self.open_response(request, cancel, Some(self.config.read_timeout))?;
        let status = resp.status().as_u16();
        let headers = collect_headers(resp.headers());

        let mut body = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            check_cancel(cancel)?;
            match resp.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if body.len().saturating_add(n) > self.config.max_response_bytes {
                        return Err(HttpError::Protocol(format!(
                            "response body exceeded max_response_bytes ({})",
                            self.config.max_response_bytes
                        )));
                    }
                    body.extend_from_slice(&buf[..n]);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(HttpError::Io(e.to_string())),
            }
        }
        Ok(HttpResponse { status, headers, body })
    }

    /// Executes an HTTP/HTTPS request and streams Server-Sent Events (`data: ...`) line by line.
    ///
    /// Returns `Err(HttpError::HttpStatus { .. })` for non-2xx HTTP responses.
    pub fn stream_sse(
        &self,
        request: &HttpRequest,
        cancel: Option<&Arc<AtomicBool>>,
        on_data: &mut dyn FnMut(&str) -> Result<bool, HttpError>,
    ) -> Result<u16, HttpError> {
        check_cancel(cancel)?;
        let mut resp = self.open_response(request, cancel, None)?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(HttpError::HttpStatus { status, body: read_error_body(&mut resp, 4096) });
        }

        for line_res in BufReader::new(resp).lines() {
            check_cancel(cancel)?;
            let line = match line_res {
                Ok(l) => l,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(HttpError::Io(e.to_string())),
            };
            let trimmed = line.trim_end_matches('\r');
            if trimmed.is_empty() || trimmed.starts_with(':') {
                continue;
            }
            if let Some(raw_data) = trimmed.strip_prefix("data:") {
                let payload = raw_data.strip_prefix(' ').unwrap_or(raw_data);
                if !on_data(payload)? {
                    break;
                }
            }
        }

        check_cancel(cancel)?;
        Ok(status)
    }

    /// Executes an HTTP/HTTPS request and streams binary response chunks (e.g., 24kHz PCM).
    ///
    /// Returns `Err(HttpError::HttpStatus { .. })` for non-2xx HTTP responses.
    pub fn stream_binary_chunks(
        &self,
        request: &HttpRequest,
        chunk_size: usize,
        cancel: Option<&Arc<AtomicBool>>,
        on_chunk: &mut dyn FnMut(&[u8]) -> Result<bool, HttpError>,
    ) -> Result<StreamSummary, HttpError> {
        check_cancel(cancel)?;
        let mut resp = self.open_response(request, cancel, None)?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(HttpError::HttpStatus { status, body: read_error_body(&mut resp, 4096) });
        }

        let mut buf = vec![0u8; chunk_size.max(64)];
        let mut total_bytes: usize = 0;
        let mut chunks_emitted: usize = 0;

        loop {
            check_cancel(cancel)?;
            match resp.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    check_cancel(cancel)?;
                    total_bytes = total_bytes.saturating_add(n);
                    chunks_emitted += 1;
                    if !on_chunk(&buf[..n])? {
                        break;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(HttpError::Io(e.to_string())),
            }
        }

        check_cancel(cancel)?;
        Ok(StreamSummary { status, total_bytes, chunks_emitted })
    }

    fn open_response(
        &self,
        request: &HttpRequest,
        cancel: Option<&Arc<AtomicBool>>,
        total_timeout: Option<Duration>,
    ) -> Result<reqwest::blocking::Response, HttpError> {
        let url = validate_request_url(&request.url)?;
        check_cancel(cancel)?;

        let client = shared_reqwest_client()?;
        let mut builder = client.request(request.method.to_reqwest(), url);
        if let Some(timeout) = total_timeout {
            builder = builder.timeout(timeout);
        }
        for (name, value) in &request.headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        if !request.body.is_empty() || request.method != HttpMethod::Get {
            builder = builder.body(request.body.clone());
        }

        let resp = builder.send().map_err(map_reqwest_error)?;
        check_cancel(cancel)?;
        Ok(resp)
    }
}

impl Default for HttpClient {
    fn default() -> Self {
        Self::new(HttpClientConfig::default())
    }
}

fn validate_request_url(raw: &str) -> Result<&str, HttpError> {
    let trimmed = raw.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        Ok(trimmed)
    } else if let Some(idx) = trimmed.find("://") {
        Err(HttpError::UnsupportedScheme(trimmed[..idx].to_string()))
    } else {
        Err(HttpError::InvalidUrl(format!("missing http:// or https:// scheme in '{}'", raw)))
    }
}

fn collect_headers(map: &reqwest::header::HeaderMap) -> Vec<(String, String)> {
    map.iter()
        .map(|(k, v)| (k.as_str().to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
        .collect()
}

fn map_reqwest_error(err: reqwest::Error) -> HttpError {
    if err.is_builder() {
        HttpError::InvalidUrl(err.to_string())
    } else if err.is_decode() {
        HttpError::Protocol(err.to_string())
    } else {
        HttpError::Io(err.to_string())
    }
}

fn check_cancel(cancel: Option<&Arc<AtomicBool>>) -> Result<(), HttpError> {
    if let Some(flag) = cancel {
        if flag.load(Ordering::Acquire) {
            return Err(HttpError::Cancelled);
        }
    }
    Ok(())
}

fn read_error_body<R: Read>(reader: &mut R, max_bytes: usize) -> String {
    let mut out = Vec::new();
    let mut buf = [0u8; 512];
    while out.len() < max_bytes {
        let to_read = (max_bytes - out.len()).min(buf.len());
        match reader.read(&mut buf[..to_read]) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&out).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    fn read_request_raw(stream: &mut TcpStream) -> String {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut raw = String::new();
        let mut content_len: usize = 0;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap() == 0 {
                break;
            }
            if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                content_len = rest.trim().parse().unwrap_or(0);
            }
            raw.push_str(&line);
            if line == "\r\n" || line == "\n" {
                break;
            }
        }
        if content_len > 0 {
            let mut body = vec![0u8; content_len];
            reader.read_exact(&mut body).unwrap();
            raw.push_str(&String::from_utf8_lossy(&body));
        }
        raw
    }

    #[test]
    fn parses_http_urls_and_rejects_https() {
        let u = ParsedUrl::parse("http://127.0.0.1:19880/tts?voice=a").unwrap();
        assert_eq!(u.host, "127.0.0.1");
        assert_eq!(u.port, 19880);
        assert_eq!(u.path_and_query, "/tts?voice=a");

        let default_port = ParsedUrl::parse("http://localhost/healthz").unwrap();
        assert_eq!(default_port.port, 80);
        assert_eq!(default_port.host_header(), "localhost");

        assert!(matches!(ParsedUrl::parse("https://example.com/v1"), Err(HttpError::UnsupportedScheme(_))));
        assert_eq!(validate_request_url("https://example.com/v1").unwrap(), "https://example.com/v1");
        assert!(matches!(validate_request_url("ftp://example.com/file"), Err(HttpError::UnsupportedScheme(_))));
    }

    #[test]
    fn supports_get_post_put_and_chunked_decoding() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            for expected in ["GET", "POST", "PUT"] {
                let (mut sock, _) = listener.accept().unwrap();
                let req = read_request_raw(&mut sock);
                assert!(req.starts_with(expected), "unexpected request: {}", req);
                let resp = if expected == "POST" {
                    concat!(
                        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n",
                        "Content-Type: text/plain\r\nConnection: close\r\n\r\n",
                        "5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n"
                    )
                    .to_string()
                } else {
                    let body = format!("ok:{}", expected);
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body)
                };
                sock.write_all(resp.as_bytes()).unwrap();
            }
        });

        let client = HttpClient::default();
        let base = format!("http://{}", addr);

        let r_get = client.send(&HttpRequest::get(format!("{}/ping", base)), None).unwrap();
        assert_eq!((r_get.status, r_get.body_text_lossy().as_str()), (200, "ok:GET"));

        let r_post = client
            .send(&HttpRequest::post(format!("{}/echo", base), b"payload".to_vec()).with_header("Content-Type", "text/plain"), None)
            .unwrap();
        assert_eq!((r_post.status, r_post.body_text_lossy().as_str()), (200, "hello world"));

        let r_put = client.send(&HttpRequest::put(format!("{}/obj", base), b"binary".to_vec()), None).unwrap();
        assert_eq!((r_put.status, r_put.body_text_lossy().as_str()), (200, "ok:PUT"));

        server.join().unwrap();
    }

    #[test]
    fn streams_chunked_sse_and_honors_cancellation() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let _ = read_request_raw(&mut sock);
            let (c1, c2, c3) = ("data: first\n\n", ": keepalive\ndata: second\n\n", "data: [DONE]\n\n");
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{}\r\n{:x}\r\n{}\r\n{:x}\r\n{}\r\n0\r\n\r\n",
                c1.len(), c1, c2.len(), c2, c3.len(), c3
            );
            sock.write_all(resp.as_bytes()).unwrap();
        });

        let client = HttpClient::default();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut events = Vec::new();
        let status = client
            .stream_sse(&HttpRequest::post(format!("http://{}/sse", addr), Vec::new()), Some(&cancel), &mut |data| {
                events.push(data.to_string());
                Ok(data != "[DONE]")
            })
            .unwrap();
        assert_eq!(status, 200);
        assert_eq!(events, vec!["first", "second", "[DONE]"]);
        server.join().unwrap();

        cancel.store(true, Ordering::SeqCst);
        let cancelled = client.stream_sse(&HttpRequest::get(format!("http://{}/sse", addr)), Some(&cancel), &mut |_| Ok(true));
        assert_eq!(cancelled, Err(HttpError::Cancelled));
    }

    #[test]
    fn streams_binary_pcm_chunks_over_chunked_transfer() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let payload: Vec<u8> = (0..1920u16).flat_map(|v| v.to_le_bytes()).collect();
        let payload_clone = payload.clone();

        let server = thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let _ = read_request_raw(&mut sock);
            sock.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: audio/pcm\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
            for part in payload_clone.chunks(640) {
                sock.write_all(format!("{:x}\r\n", part.len()).as_bytes()).unwrap();
                sock.write_all(part).unwrap();
                sock.write_all(b"\r\n").unwrap();
            }
            sock.write_all(b"0\r\n\r\n").unwrap();
        });

        let client = HttpClient::default();
        let mut received = Vec::new();
        let summary = client
            .stream_binary_chunks(&HttpRequest::post(format!("http://{}/pcm", addr), b"{}".to_vec()), 960, None, &mut |chunk| {
                received.extend_from_slice(chunk);
                Ok(true)
            })
            .unwrap();

        assert_eq!(summary.status, 200);
        assert_eq!(summary.total_bytes, payload.len());
        assert!(summary.chunks_emitted >= 2);
        assert_eq!(received, payload);
        server.join().unwrap();
    }
}
