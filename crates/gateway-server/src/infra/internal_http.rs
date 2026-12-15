//! Unified internal async HTTP client backed by a shared `reqwest::Client`.
//!
//! - Uses a process-wide pooled `reqwest::Client` (HTTP/1.1 keep-alive & connection
//!   reuse, rustls TLS for `https://`, and direct connections bypassing ambient HTTP proxies)
//!   for both plaintext `http://` (or `host:port`) endpoints such as local `cosyvoice-tts :19880`
//!   and `voice-media`, as well as `https://` endpoints.
//! - Honors the caller-provided per-request `timeout: Duration` with zero `curl` child-process
//!   overhead and no hand-rolled `TcpStream` HTTP parsing.

use std::str::FromStr;
use std::sync::OnceLock;
use std::time::Duration;

use reqwest::header::{HeaderName, HeaderValue};
use reqwest::{Client, Method};

/// Binary-safe HTTP response returned by the internal HTTP client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InternalHttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

impl InternalHttpResponse {
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn text_lossy(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

fn shared_client() -> Result<&'static Client, String> {
    static CLIENT: OnceLock<Result<Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            Client::builder()
                .pool_idle_timeout(Duration::from_secs(60))
                .pool_max_idle_per_host(8)
                .tcp_keepalive(Duration::from_secs(30))
                .no_proxy()
                .build()
                .map_err(|e| format!("failed to initialize reqwest async client: {}", e))
        })
        .as_ref()
        .map_err(|e| e.clone())
}

/// Execute an HTTP `GET` request returning raw response bytes.
pub async fn get_bytes(
    url: &str,
    headers: &[(&str, &str)],
    timeout: Duration,
) -> Result<InternalHttpResponse, String> {
    request_bytes("GET", url, headers, None, timeout).await
}

/// Execute an HTTP `POST` request with a raw byte payload, returning raw response bytes.
pub async fn post_bytes(
    url: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    timeout: Duration,
) -> Result<InternalHttpResponse, String> {
    request_bytes("POST", url, headers, Some(body), timeout).await
}

/// Execute an HTTP request using the shared pooled `reqwest::Client`.
pub async fn request_bytes(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<InternalHttpResponse, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err("empty HTTP request URL".to_string());
    }

    let normalized = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{}", trimmed)
    };

    let parsed_method = Method::from_str(method.trim())
        .map_err(|e| format!("invalid HTTP method '{}': {}", method, e))?;

    let client = shared_client()?;
    let mut req = client.request(parsed_method, &normalized).timeout(timeout);

    for (k, v) in headers {
        let name = HeaderName::from_bytes(k.trim().as_bytes())
            .map_err(|e| format!("invalid HTTP header name '{}': {}", k, e))?;
        let value = HeaderValue::from_str(v)
            .map_err(|e| format!("invalid HTTP header value for '{}': {}", k, e))?;
        req = req.header(name, value);
    }

    if let Some(payload) = body {
        req = req.body(payload.to_vec());
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format!("HTTP {} {} failed: {}", method, normalized, e))?;
    let status = resp.status().as_u16();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("failed to read HTTP response body from {}: {}", normalized, e))?;

    Ok(InternalHttpResponse {
        status,
        body: bytes.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread;

    #[tokio::test]
    async fn pure_std_http_get_and_binary_post_work_over_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                reader.read_line(&mut req_line).unwrap();
                let mut content_len = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                let mut req_body = vec![0u8; content_len];
                if content_len > 0 {
                    reader.read_exact(&mut req_body).unwrap();
                }

                if req_line.starts_with("GET /health ") {
                    let body = br#"{"speakers":["my_voice"]}"#;
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    stream.write_all(head.as_bytes()).unwrap();
                    stream.write_all(body).unwrap();
                } else {
                    // Return binary non-UTF-8 WAV header bytes to verify binary fidelity.
                    let wav_stub: [u8; 8] = [0x52, 0x49, 0x46, 0x46, 0xFF, 0xFE, 0x00, 0x80];
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        wav_stub.len()
                    );
                    stream.write_all(head.as_bytes()).unwrap();
                    stream.write_all(&wav_stub).unwrap();
                }
                let _ = stream.flush();
            }
        });

        let get_resp = get_bytes(
            &format!("http://{}/health", addr),
            &[],
            Duration::from_secs(2),
        )
        .await
        .expect("loopback GET");
        assert_eq!(get_resp.status, 200);
        assert!(get_resp.text_lossy().contains("my_voice"));

        let post_resp = post_bytes(
            &format!("http://{}/tts", addr),
            &[("Content-Type", "application/json")],
            br#"{"text":"hi"}"#,
            Duration::from_secs(2),
        )
        .await
        .expect("loopback POST");
        assert_eq!(post_resp.status, 200);
        assert_eq!(
            post_resp.body,
            vec![0x52, 0x49, 0x46, 0x46, 0xFF, 0xFE, 0x00, 0x80]
        );

        server.join().unwrap();
    }

    #[tokio::test]
    async fn reuses_keep_alive_connection_across_requests() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept single keep-alive socket");
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            for i in 0..2 {
                let mut req_line = String::new();
                reader.read_line(&mut req_line).unwrap();
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                }
                let body = if i == 0 { b"pong1" } else { b"pong2" };
                let conn = if i == 0 { "keep-alive" } else { "close" };
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: {}\r\n\r\n",
                    body.len(),
                    conn
                );
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(body).unwrap();
                let _ = stream.flush();
            }
        });

        let r1 = get_bytes(
            &format!("http://{}/ping1", addr),
            &[],
            Duration::from_secs(2),
        )
        .await
        .expect("first keep-alive GET");
        assert!(r1.is_success());
        assert_eq!(r1.text_lossy(), "pong1");

        let r2 = get_bytes(
            &format!("http://{}/ping2", addr),
            &[],
            Duration::from_secs(2),
        )
        .await
        .expect("second keep-alive GET");
        assert!(r2.is_success());
        assert_eq!(r2.text_lossy(), "pong2");

        server.join().unwrap();
    }

    #[tokio::test]
    async fn rejects_empty_url() {
        let err = get_bytes("   ", &[], Duration::from_secs(1))
            .await
            .unwrap_err();
        assert!(err.contains("empty HTTP request URL"));
    }
}
