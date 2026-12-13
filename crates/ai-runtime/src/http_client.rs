//! Pure `std::net::TcpStream` HTTP/1.1 client for `ai-runtime`.
//!
//! Features:
//! - Zero external crate dependencies (compatible with `rustc 1.63.0`).
//! - Supports `GET`, `POST`, and `PUT` methods.
//! - Supports `Content-Length`, `Transfer-Encoding: chunked`, and EOF-terminated bodies.
//! - Line-by-line streaming SSE (`data: ...`) callback parser.
//! - Streaming binary PCM chunk reader.
//! - Configurable connect/read/write timeouts and `Arc<AtomicBool>` hard cancellation.

use std::error::Error;
use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// HTTP methods supported by the pure-std HTTP/1.1 client.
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
            HttpError::HttpStatus { status, body } => {
                write!(f, "HTTP status {}: {}", status, body)
            }
            HttpError::Cancelled => write!(f, "HTTP request cancelled"),
        }
    }
}

impl Error for HttpError {}

/// Outgoing HTTP/1.1 request.
#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: HttpMethod,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpRequest {
    pub fn new(method: HttpMethod, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    pub fn get(url: impl Into<String>) -> Self {
        Self::new(HttpMethod::Get, url)
    }

    pub fn post(url: impl Into<String>, body: Vec<u8>) -> Self {
        Self {
            method: HttpMethod::Post,
            url: url.into(),
            headers: Vec::new(),
            body,
        }
    }

    pub fn put(url: impl Into<String>, body: Vec<u8>) -> Self {
        Self {
            method: HttpMethod::Put,
            url: url.into(),
            headers: Vec::new(),
            body,
        }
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

/// Complete buffered HTTP/1.1 response.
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
                "https:// requires TLS terminator/proxy; pure std TcpStream supports http://",
            )));
        } else if let Some(idx) = trimmed.find("://") {
            return Err(HttpError::UnsupportedScheme(trimmed[..idx].to_string()));
        } else {
            return Err(HttpError::InvalidUrl(format!(
                "missing http:// scheme in '{}'",
                raw
            )));
        };

        let (authority, path_and_query) = match rest.find('/') {
            Some(idx) => (&rest[..idx], rest[idx..].to_string()),
            None => match rest.find('?') {
                Some(qidx) => (&rest[..qidx], format!("/{}", &rest[qidx..])),
                None => (rest, String::from("/")),
            },
        };

        if authority.is_empty() {
            return Err(HttpError::InvalidUrl(format!(
                "empty host in '{}'",
                raw
            )));
        }

        let (host, port) = if authority.starts_with('[') {
            // IPv6 literal, e.g., [::1]:8080
            let close = authority.find(']').ok_or_else(|| {
                HttpError::InvalidUrl(format!("unclosed IPv6 literal in '{}'", raw))
            })?;
            let h = authority[1..close].to_string();
            let after_bracket = &authority[close + 1..];
            let p = if after_bracket.is_empty() {
                80
            } else if let Some(port_str) = after_bracket.strip_prefix(':') {
                port_str.parse::<u16>().map_err(|_| {
                    HttpError::InvalidUrl(format!("invalid port '{}' in '{}'", port_str, raw))
                })?
            } else {
                return Err(HttpError::InvalidUrl(format!(
                    "unexpected authority suffix '{}' in '{}'",
                    after_bracket, raw
                )));
            };
            (h, p)
        } else if let Some(colon) = authority.rfind(':') {
            let h = authority[..colon].to_string();
            let port_str = &authority[colon + 1..];
            let p = port_str.parse::<u16>().map_err(|_| {
                HttpError::InvalidUrl(format!("invalid port '{}' in '{}'", port_str, raw))
            })?;
            (h, p)
        } else {
            (authority.to_string(), 80)
        };

        if host.is_empty() {
            return Err(HttpError::InvalidUrl(format!(
                "empty host in '{}'",
                raw
            )));
        }

        Ok(Self {
            host,
            port,
            path_and_query,
        })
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

/// Pure-std HTTP/1.1 client backed by `std::net::TcpStream`.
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

    /// Executes an HTTP/1.1 request and buffers the full decoded response body.
    pub fn send(
        &self,
        request: &HttpRequest,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> Result<HttpResponse, HttpError> {
        check_cancel(cancel)?;
        let (head, mut body_reader) = self.open_response(request, cancel)?;

        let mut body = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            check_cancel(cancel)?;
            match body_reader.read(&mut buf) {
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

        Ok(HttpResponse {
            status: head.status,
            headers: head.headers,
            body,
        })
    }

    /// Executes an HTTP/1.1 request and streams Server-Sent Events (`data: ...`) line by line.
    ///
    /// Returns `Err(HttpError::HttpStatus { .. })` for non-2xx HTTP responses.
    /// The callback receives each `data:` payload and returns `Ok(true)` to continue or
    /// `Ok(false)` to stop early cleanly.
    pub fn stream_sse(
        &self,
        request: &HttpRequest,
        cancel: Option<&Arc<AtomicBool>>,
        on_data: &mut dyn FnMut(&str) -> Result<bool, HttpError>,
    ) -> Result<u16, HttpError> {
        check_cancel(cancel)?;
        let (head, mut body_reader) = self.open_response(request, cancel)?;

        if !(200..300).contains(&head.status) {
            let err_body = read_error_body(&mut body_reader, 4096);
            return Err(HttpError::HttpStatus {
                status: head.status,
                body: err_body,
            });
        }

        let mut line_reader = BufReader::new(body_reader);
        let mut line = String::new();

        loop {
            check_cancel(cancel)?;
            line.clear();
            match line_reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    check_cancel(cancel)?;
                    let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
                    if trimmed.is_empty() || trimmed.starts_with(':') {
                        continue;
                    }
                    if let Some(raw_data) = trimmed.strip_prefix("data:") {
                        let payload = raw_data.strip_prefix(' ').unwrap_or(raw_data);
                        let keep_going = on_data(payload)?;
                        if !keep_going {
                            break;
                        }
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(HttpError::Io(e.to_string())),
            }
        }

        check_cancel(cancel)?;
        Ok(head.status)
    }

    /// Executes an HTTP/1.1 request and streams binary response chunks (e.g., 24kHz PCM).
    ///
    /// Returns `Err(HttpError::HttpStatus { .. })` for non-2xx HTTP responses.
    /// The callback receives each non-empty chunk slice and returns `Ok(true)` to continue
    /// or `Ok(false)` to stop early cleanly.
    pub fn stream_binary_chunks(
        &self,
        request: &HttpRequest,
        chunk_size: usize,
        cancel: Option<&Arc<AtomicBool>>,
        on_chunk: &mut dyn FnMut(&[u8]) -> Result<bool, HttpError>,
    ) -> Result<StreamSummary, HttpError> {
        check_cancel(cancel)?;
        let (head, mut body_reader) = self.open_response(request, cancel)?;

        if !(200..300).contains(&head.status) {
            let err_body = read_error_body(&mut body_reader, 4096);
            return Err(HttpError::HttpStatus {
                status: head.status,
                body: err_body,
            });
        }

        let buf_len = chunk_size.max(64);
        let mut buf = vec![0u8; buf_len];
        let mut total_bytes: usize = 0;
        let mut chunks_emitted: usize = 0;

        loop {
            check_cancel(cancel)?;
            match body_reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    check_cancel(cancel)?;
                    total_bytes = total_bytes.saturating_add(n);
                    chunks_emitted += 1;
                    let keep_going = on_chunk(&buf[..n])?;
                    if !keep_going {
                        break;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(HttpError::Io(e.to_string())),
            }
        }

        check_cancel(cancel)?;
        Ok(StreamSummary {
            status: head.status,
            total_bytes,
            chunks_emitted,
        })
    }

    fn open_response(
        &self,
        request: &HttpRequest,
        cancel: Option<&Arc<AtomicBool>>,
    ) -> Result<(ResponseHead, HttpBodyReader<BufReader<TcpStream>>), HttpError> {
        let parsed = ParsedUrl::parse(&request.url)?;
        check_cancel(cancel)?;

        let mut stream = connect_with_timeout(
            &parsed.host,
            parsed.port,
            self.config.connect_timeout,
            cancel,
        )?;
        stream
            .set_read_timeout(Some(self.config.read_timeout))
            .map_err(|e| HttpError::Io(e.to_string()))?;
        stream
            .set_write_timeout(Some(self.config.write_timeout))
            .map_err(|e| HttpError::Io(e.to_string()))?;

        check_cancel(cancel)?;
        write_http_request(&mut stream, &parsed, request)?;

        check_cancel(cancel)?;
        let mut reader = BufReader::new(stream);
        let head = read_response_head(&mut reader, cancel)?;

        let mode = determine_body_mode(&head);
        let body_reader = HttpBodyReader::new(reader, mode);
        Ok((head, body_reader))
    }
}

impl Default for HttpClient {
    fn default() -> Self {
        Self::new(HttpClientConfig::default())
    }
}

#[derive(Debug)]
struct ResponseHead {
    status: u16,
    headers: Vec<(String, String)>,
}

impl ResponseHead {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BodyMode {
    ContentLength(usize),
    Chunked,
    UntilEof,
}

fn determine_body_mode(head: &ResponseHead) -> BodyMode {
    if head.status == 204 || head.status == 304 || (100..200).contains(&head.status) {
        return BodyMode::ContentLength(0);
    }
    if let Some(te) = head.header("transfer-encoding") {
        if te
            .split(',')
            .any(|part| part.trim().eq_ignore_ascii_case("chunked"))
        {
            return BodyMode::Chunked;
        }
    }
    if let Some(cl) = head.header("content-length") {
        if let Ok(n) = cl.trim().parse::<usize>() {
            return BodyMode::ContentLength(n);
        }
    }
    BodyMode::UntilEof
}

fn check_cancel(cancel: Option<&Arc<AtomicBool>>) -> Result<(), HttpError> {
    if let Some(flag) = cancel {
        if flag.load(Ordering::Acquire) {
            return Err(HttpError::Cancelled);
        }
    }
    Ok(())
}

fn connect_with_timeout(
    host: &str,
    port: u16,
    timeout: Duration,
    cancel: Option<&Arc<AtomicBool>>,
) -> Result<TcpStream, HttpError> {
    let addrs = (host, port)
        .to_socket_addrs()
        .map_err(|e| HttpError::Io(format!("resolve {}:{}: {}", host, port, e)))?;

    let mut last_err: Option<io::Error> = None;
    for addr in addrs {
        check_cancel(cancel)?;
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(stream) => return Ok(stream),
            Err(e) => last_err = Some(e),
        }
    }

    match last_err {
        Some(e) => Err(HttpError::Io(format!("connect {}:{}: {}", host, port, e))),
        None => Err(HttpError::Io(format!(
            "no socket addresses resolved for {}:{}",
            host, port
        ))),
    }
}

fn write_http_request(
    stream: &mut TcpStream,
    parsed: &ParsedUrl,
    request: &HttpRequest,
) -> Result<(), HttpError> {
    let mut raw = Vec::with_capacity(256 + request.body.len());
    let head_line = format!(
        "{} {} HTTP/1.1\r\n",
        request.method.as_str(),
        parsed.path_and_query
    );
    raw.extend_from_slice(head_line.as_bytes());

    let mut has_host = false;
    let mut has_connection = false;
    let mut has_content_length = false;

    for (name, value) in &request.headers {
        if name.eq_ignore_ascii_case("host") {
            has_host = true;
        } else if name.eq_ignore_ascii_case("connection") {
            has_connection = true;
        } else if name.eq_ignore_ascii_case("content-length") {
            has_content_length = true;
        }
        raw.extend_from_slice(name.as_bytes());
        raw.extend_from_slice(b": ");
        raw.extend_from_slice(value.as_bytes());
        raw.extend_from_slice(b"\r\n");
    }

    if !has_host {
        raw.extend_from_slice(format!("Host: {}\r\n", parsed.host_header()).as_bytes());
    }
    if !has_connection {
        raw.extend_from_slice(b"Connection: close\r\n");
    }
    if !has_content_length && (!request.body.is_empty() || request.method != HttpMethod::Get) {
        raw.extend_from_slice(format!("Content-Length: {}\r\n", request.body.len()).as_bytes());
    }
    raw.extend_from_slice(b"\r\n");
    raw.extend_from_slice(&request.body);

    stream
        .write_all(&raw)
        .map_err(|e| HttpError::Io(format!("write request: {}", e)))?;
    stream
        .flush()
        .map_err(|e| HttpError::Io(format!("flush request: {}", e)))?;
    Ok(())
}

fn read_response_head<R: BufRead>(
    reader: &mut R,
    cancel: Option<&Arc<AtomicBool>>,
) -> Result<ResponseHead, HttpError> {
    check_cancel(cancel)?;
    let mut status_line = String::new();
    let n = reader
        .read_line(&mut status_line)
        .map_err(|e| HttpError::Io(format!("read status line: {}", e)))?;
    if n == 0 {
        return Err(HttpError::Protocol(String::from(
            "empty response from server (connection closed before status line)",
        )));
    }

    let trimmed = status_line.trim_end_matches(&['\r', '\n'][..]);
    let mut parts = trimmed.split_whitespace();
    let version = parts.next().ok_or_else(|| {
        HttpError::Protocol(format!("malformed HTTP status line: '{}'", trimmed))
    })?;
    if !version.starts_with("HTTP/1.") {
        return Err(HttpError::Protocol(format!(
            "unsupported HTTP version '{}' in status line",
            version
        )));
    }
    let status_str = parts.next().ok_or_else(|| {
        HttpError::Protocol(format!("missing status code in '{}'", trimmed))
    })?;
    let status = status_str.parse::<u16>().map_err(|_| {
        HttpError::Protocol(format!("invalid status code '{}'", status_str))
    })?;

    let mut headers = Vec::new();
    loop {
        check_cancel(cancel)?;
        let mut line = String::new();
        let read_len = reader
            .read_line(&mut line)
            .map_err(|e| HttpError::Io(format!("read header line: {}", e)))?;
        if read_len == 0 {
            break;
        }
        let clean = line.trim_end_matches(&['\r', '\n'][..]);
        if clean.is_empty() {
            break;
        }
        if let Some(colon) = clean.find(':') {
            let name = clean[..colon].trim().to_string();
            let value = clean[colon + 1..].trim().to_string();
            headers.push((name, value));
        }
    }

    Ok(ResponseHead { status, headers })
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

/// Streaming HTTP/1.1 body reader supporting `Content-Length`, `Transfer-Encoding: chunked`,
/// and EOF-terminated bodies.
struct HttpBodyReader<R: BufRead> {
    inner: R,
    mode: BodyMode,
    remaining: usize,
    chunk_finished: bool,
}

impl<R: BufRead> HttpBodyReader<R> {
    fn new(inner: R, mode: BodyMode) -> Self {
        let remaining = match mode {
            BodyMode::ContentLength(n) => n,
            BodyMode::Chunked | BodyMode::UntilEof => 0,
        };
        Self {
            inner,
            mode,
            remaining,
            chunk_finished: false,
        }
    }

    fn read_next_chunk_size(&mut self) -> io::Result<usize> {
        let mut line = String::new();
        let n = self.inner.read_line(&mut line)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "unexpected EOF reading chunk size",
            ));
        }
        let trimmed = line.trim();
        let hex_part = trimmed.split(';').next().unwrap_or("").trim();
        usize::from_str_radix(hex_part, 16).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid chunk size '{}'", trimmed),
            )
        })
    }

    fn consume_crlf(&mut self) -> io::Result<()> {
        let mut line = String::new();
        let _ = self.inner.read_line(&mut line)?;
        Ok(())
    }

    fn consume_trailers(&mut self) -> io::Result<()> {
        loop {
            let mut line = String::new();
            let n = self.inner.read_line(&mut line)?;
            if n == 0 || line == "\r\n" || line == "\n" {
                break;
            }
        }
        Ok(())
    }
}

impl<R: BufRead> Read for HttpBodyReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        match self.mode {
            BodyMode::UntilEof => self.inner.read(buf),
            BodyMode::ContentLength(_) => {
                if self.remaining == 0 {
                    return Ok(0);
                }
                let to_read = buf.len().min(self.remaining);
                let n = self.inner.read(&mut buf[..to_read])?;
                self.remaining -= n;
                Ok(n)
            }
            BodyMode::Chunked => {
                if self.chunk_finished {
                    return Ok(0);
                }
                while self.remaining == 0 {
                    let next_size = self.read_next_chunk_size()?;
                    if next_size == 0 {
                        self.consume_trailers()?;
                        self.chunk_finished = true;
                        return Ok(0);
                    }
                    self.remaining = next_size;
                }
                let to_read = buf.len().min(self.remaining);
                let n = self.inner.read(&mut buf[..to_read])?;
                if n == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "unexpected EOF inside chunked payload",
                    ));
                }
                self.remaining -= n;
                if self.remaining == 0 {
                    self.consume_crlf()?;
                }
                Ok(n)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn read_request_raw(stream: &mut TcpStream) -> String {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut raw = String::new();
        let mut content_len: usize = 0;
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).unwrap();
            if n == 0 {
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
        let u = ParsedUrl::parse("http://127.0.0.1:19880/v1/tts/stream?voice=a").unwrap();
        assert_eq!(u.host, "127.0.0.1");
        assert_eq!(u.port, 19880);
        assert_eq!(u.path_and_query, "/v1/tts/stream?voice=a");

        let default_port = ParsedUrl::parse("http://localhost/healthz").unwrap();
        assert_eq!(default_port.port, 80);
        assert_eq!(default_port.host_header(), "localhost");

        assert!(matches!(
            ParsedUrl::parse("https://example.com/v1"),
            Err(HttpError::UnsupportedScheme(_))
        ));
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
                    // Chunked response
                    concat!(
                        "HTTP/1.1 200 OK\r\n",
                        "Transfer-Encoding: chunked\r\n",
                        "Content-Type: text/plain\r\n\r\n",
                        "5\r\nhello\r\n",
                        "6\r\n world\r\n",
                        "0\r\n\r\n"
                    )
                    .to_string()
                } else {
                    let body = format!("ok:{}", expected);
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                        body.len(),
                        body
                    )
                };
                sock.write_all(resp.as_bytes()).unwrap();
            }
        });

        let client = HttpClient::default();
        let base = format!("http://{}", addr);

        let r_get = client.send(&HttpRequest::get(format!("{}/ping", base)), None).unwrap();
        assert_eq!(r_get.status, 200);
        assert_eq!(r_get.body_text_lossy(), "ok:GET");

        let r_post = client
            .send(
                &HttpRequest::post(format!("{}/echo", base), b"payload".to_vec())
                    .with_header("Content-Type", "text/plain"),
                None,
            )
            .unwrap();
        assert_eq!(r_post.status, 200);
        assert_eq!(r_post.body_text_lossy(), "hello world");

        let r_put = client
            .send(
                &HttpRequest::put(format!("{}/obj", base), b"binary".to_vec()),
                None,
            )
            .unwrap();
        assert_eq!(r_put.status, 200);
        assert_eq!(r_put.body_text_lossy(), "ok:PUT");

        server.join().unwrap();
    }

    #[test]
    fn streams_chunked_sse_and_honors_cancellation() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let _ = read_request_raw(&mut sock);
            let chunk1 = "data: first\n\n";
            let chunk2 = ": keepalive\ndata: second\n\n";
            let chunk3 = "data: [DONE]\n\n";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{}\r\n{:x}\r\n{}\r\n{:x}\r\n{}\r\n0\r\n\r\n",
                chunk1.len(),
                chunk1,
                chunk2.len(),
                chunk2,
                chunk3.len(),
                chunk3
            );
            sock.write_all(resp.as_bytes()).unwrap();
        });

        let client = HttpClient::default();
        let cancel = Arc::new(AtomicBool::new(false));
        let mut events = Vec::new();
        let status = client
            .stream_sse(
                &HttpRequest::post(format!("http://{}/sse", addr), Vec::new()),
                Some(&cancel),
                &mut |data| {
                    events.push(data.to_string());
                    Ok(data != "[DONE]")
                },
            )
            .unwrap();
        assert_eq!(status, 200);
        assert_eq!(events, vec!["first", "second", "[DONE]"]);
        server.join().unwrap();

        // Pre-cancelled request fails immediately without connecting.
        cancel.store(true, Ordering::SeqCst);
        let cancelled = client.stream_sse(
            &HttpRequest::get(format!("http://{}/sse", addr)),
            Some(&cancel),
            &mut |_| Ok(true),
        );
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
                b"HTTP/1.1 200 OK\r\nContent-Type: audio/pcm\r\nTransfer-Encoding: chunked\r\n\r\n",
            )
            .unwrap();
            for part in payload_clone.chunks(640) {
                sock.write_all(format!("{:x}\r\n", part.len()).as_bytes())
                    .unwrap();
                sock.write_all(part).unwrap();
                sock.write_all(b"\r\n").unwrap();
            }
            sock.write_all(b"0\r\n\r\n").unwrap();
        });

        let client = HttpClient::default();
        let mut received = Vec::new();
        let summary = client
            .stream_binary_chunks(
                &HttpRequest::post(format!("http://{}/pcm", addr), b"{}".to_vec()),
                960,
                None,
                &mut |chunk| {
                    received.extend_from_slice(chunk);
                    Ok(true)
                },
            )
            .unwrap();

        assert_eq!(summary.status, 200);
        assert_eq!(summary.total_bytes, payload.len());
        assert!(summary.chunks_emitted >= 2);
        assert_eq!(received, payload);
        server.join().unwrap();
    }
}
