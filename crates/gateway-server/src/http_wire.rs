//! HTTP/1.1 wire types (`HttpRequest`, `HttpResponse`) and formatting helpers.

use std::collections::BTreeMap;

use crate::config::GatewayConfig;
use crate::json::json_string;

/// Format a Unix epoch second timestamp into an ISO-8601 UTC string (`YYYY-MM-DDTHH:MM:SSZ`).
pub(crate) fn format_unix_iso(ts: u64) -> String {
    let days = (ts / 86_400) as i64;
    let rem = ts % 86_400;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    // Howard Hinnant civil-from-days algorithm
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        year, m, d, hour, minute, second
    )
}

pub(crate) async fn send_smtp_verification_email(
    cfg: &GatewayConfig,
    to_email: &str,
    code: &str,
) -> Result<(), String> {
    let host = match cfg.smtp_host.as_deref() {
        Some(h) if !h.trim().is_empty() => h.trim(),
        _ => return Ok(()),
    };
    let port = cfg.smtp_port.unwrap_or(465);
    let username = cfg.smtp_username.as_deref().unwrap_or("").trim();
    let password = cfg.smtp_password.as_deref().unwrap_or("");
    let from_addr = cfg.smtp_from.as_deref().unwrap_or(username).trim();
    if from_addr.is_empty() || username.is_empty() || password.is_empty() {
        return Err("SMTP credentials incomplete".to_string());
    }
    let body = format!(
        "Your verification code is: {code}\nValid for 10 minutes. If you did not request this, please ignore."
    );
    crate::infra::smtp::send_email(
        &crate::infra::smtp::SmtpConfig {
            host,
            port,
            use_tls: true,
            username,
            password,
        },
        &crate::infra::smtp::SmtpMessage {
            from_name: "Universal Agent",
            from_email: from_addr,
            to_email,
            subject: "Universal Agent Registration Verification Code",
            body: &body,
        },
    )
    .await
}

#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub headers: BTreeMap<String, String>,
    pub body: String,
    /// Raw unmodified request bytes (preserves binary uploads such as PDF/DOCX multipart bodies).
    pub raw_body: Vec<u8>,
}

impl HttpRequest {
    pub fn new(method: &str, path: &str) -> Self {
        Self {
            method: method.to_ascii_uppercase(),
            path: path.to_string(),
            headers: BTreeMap::new(),
            body: String::new(),
            raw_body: Vec::new(),
        }
    }

    pub fn with_raw_body(mut self, bytes: Vec<u8>) -> Self {
        self.raw_body = bytes;
        self
    }

    /// Returns raw request bytes if populated, falling back to `self.body.as_bytes()`.
    pub fn body_bytes(&self) -> &[u8] {
        if !self.raw_body.is_empty() {
            &self.raw_body
        } else {
            self.body.as_bytes()
        }
    }

    pub fn with_header(mut self, key: &str, value: &str) -> Self {
        self.headers
            .insert(key.to_ascii_lowercase(), value.to_string());
        self
    }

    pub fn with_body(mut self, body: &str) -> Self {
        self.body = body.to_string();
        self
    }

    pub fn header(&self, key: &str) -> Option<&str> {
        self.headers
            .get(&key.to_ascii_lowercase())
            .map(|s| s.as_str())
    }

    pub fn bearer_token(&self) -> Option<&str> {
        let auth = self.header("authorization")?;
        auth.strip_prefix("Bearer ")
            .or_else(|| auth.strip_prefix("bearer "))
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
    }

    pub fn extract_cookie(&self, name: &str) -> Option<String> {
        let raw = self.header("cookie")?;
        for part in raw.split(';') {
            if let Some((k, v)) = part.trim().split_once('=') {
                if k.trim() == name {
                    let val = v.trim();
                    if !val.is_empty() {
                        return Some(val.to_string());
                    }
                }
            }
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: String,
    pub extra_headers: Vec<(String, String)>,
    pub body: String,
    pub raw_body: Option<Vec<u8>>,
}

impl HttpResponse {
    pub fn json(status: u16, body: String) -> Self {
        Self {
            status,
            content_type: "application/json; charset=utf-8".to_string(),
            extra_headers: Vec::new(),
            body,
            raw_body: None,
        }
    }

    pub fn sse(status: u16, body: String) -> Self {
        Self {
            status,
            content_type: "text/event-stream; charset=utf-8".to_string(),
            extra_headers: Vec::new(),
            body,
            raw_body: None,
        }
    }

    pub fn bytes(status: u16, content_type: &str, bytes: Vec<u8>) -> Self {
        Self {
            status,
            content_type: content_type.to_string(),
            extra_headers: Vec::new(),
            body: String::new(),
            raw_body: Some(bytes),
        }
    }

    pub fn with_header(mut self, name: &str, value: String) -> Self {
        self.extra_headers.push((name.to_string(), value));
        self
    }

    pub fn with_headers(mut self, headers: Vec<(String, String)>) -> Self {
        self.extra_headers.extend(headers);
        self
    }

    pub fn error(status: u16, code: &str, message: &str) -> Self {
        Self::json(
            status,
            format!(
                r#"{{"error":{},"message":{}}}"#,
                json_string(code),
                json_string(message)
            ),
        )
    }

    #[allow(dead_code)]
    pub(crate) fn reason_phrase(status: u16) -> &'static str {
        match status {
            200 => "OK",
            201 => "Created",
            204 => "No Content",
            400 => "Bad Request",
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            409 => "Conflict",
            413 => "Payload Too Large",
            429 => "Too Many Requests",
            501 => "Not Implemented",
            502 => "Bad Gateway",
            503 => "Service Unavailable",
            _ => "Internal Server Error",
        }
    }
}


/// Format a user ID as a JSON integer when numeric (PostgreSQL BIGSERIAL), falling back to JSON string.
pub(crate) fn json_user_id(id: &str) -> String {
    let trimmed = id.trim();
    if !trimmed.is_empty() && trimmed.parse::<i64>().is_ok() {
        trimmed.to_string()
    } else {
        json_string(trimmed)
    }
}
