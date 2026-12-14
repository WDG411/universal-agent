//! Unified internal HTTP client with transport strategy selection.
//!
//! - For plaintext `http://` (or `host:port`) endpoints such as local `cosyvoice-tts :19880`
//!   and `voice-media`, executes directly over pure-std `TcpStream` via
//!   [`crate::prod_adapters::http_request_bytes`] with zero `curl` child-process overhead.
//! - For `https://` endpoints, delegates to `curl` with strict timeouts and `--data-binary @-`.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::prod_adapters::http_request_bytes;

/// Binary-safe HTTP response returned by [`InternalHttpClient`].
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

/// Split a full `http://host:port/path?q` URL into `(origin, path_and_query)`.
fn split_http_url(url: &str) -> Result<(&str, &str), String> {
    let trimmed = url.trim();
    let without_scheme = trimmed
        .strip_prefix("http://")
        .ok_or_else(|| format!("expected http:// URL, got '{}'", trimmed))?;
    match without_scheme.find('/') {
        Some(idx) => {
            let split_at = "http://".len() + idx;
            Ok((&trimmed[..split_at], &trimmed[split_at..]))
        }
        None => Ok((trimmed, "/")),
    }
}

/// Execute an HTTP `GET` request returning raw response bytes.
pub fn get_bytes(
    url: &str,
    headers: &[(&str, &str)],
    timeout: Duration,
) -> Result<InternalHttpResponse, String> {
    request_bytes("GET", url, headers, None, timeout)
}

/// Execute an HTTP `POST` request with a raw byte payload, returning raw response bytes.
pub fn post_bytes(
    url: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    timeout: Duration,
) -> Result<InternalHttpResponse, String> {
    request_bytes("POST", url, headers, Some(body), timeout)
}

/// Execute an HTTP request using the pure-std TCP strategy for `http://` and `curl` for `https://`.
pub fn request_bytes(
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
    if trimmed.starts_with("https://") {
        return curl_request_bytes(method, trimmed, headers, body, timeout);
    }

    let normalized = if trimmed.starts_with("http://") {
        trimmed.to_string()
    } else {
        format!("http://{}", trimmed)
    };
    let (origin, path) = split_http_url(&normalized)?;
    let resp = http_request_bytes(origin, 80, method, path, headers, body, timeout)?;
    Ok(InternalHttpResponse {
        status: resp.status,
        body: resp.body,
    })
}

fn curl_request_bytes(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<InternalHttpResponse, String> {
    let max_secs = timeout.as_secs().max(1).to_string();
    let mut cmd = Command::new("curl");
    cmd.args(["-sS", "--max-time", &max_secs, "-X", method]);
    for (k, v) in headers {
        cmd.arg("-H").arg(format!("{}: {}", k, v));
    }
    if body.is_some() {
        cmd.args(["--data-binary", "@-"]);
    }
    // Append HTTP status code on the final line so binary body bytes remain intact before it.
    cmd.args(["-w", "\n%{http_code}", url])
        .stdin(if body.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn curl for {}: {}", url, e))?;
    if let Some(payload) = body {
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(payload)
                .map_err(|e| format!("failed to write curl request body: {}", e))?;
        }
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("failed to wait for curl: {}", e))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("curl request failed: {}", stderr.trim()));
    }
    let nl_pos = match out.stdout.iter().rposition(|&b| b == b'\n') {
        Some(pos) => pos,
        None => return Err("curl output missing status code delimiter".to_string()),
    };
    let status_str = String::from_utf8_lossy(&out.stdout[nl_pos + 1..]);
    let status = status_str
        .trim()
        .parse::<u16>()
        .map_err(|_| format!("invalid HTTP status from curl: '{}'", status_str.trim()))?;
    Ok(InternalHttpResponse {
        status,
        body: out.stdout[..nl_pos].to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn pure_std_http_get_and_binary_post_work_over_loopback() {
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
        .expect("loopback GET");
        assert_eq!(get_resp.status, 200);
        assert!(get_resp.text_lossy().contains("my_voice"));

        let post_resp = post_bytes(
            &format!("http://{}/tts", addr),
            &[("Content-Type", "application/json")],
            br#"{"text":"hi"}"#,
            Duration::from_secs(2),
        )
        .expect("loopback POST");
        assert_eq!(post_resp.status, 200);
        assert_eq!(
            post_resp.body,
            vec![0x52, 0x49, 0x46, 0x46, 0xFF, 0xFE, 0x00, 0x80]
        );

        server.join().unwrap();
    }
}
