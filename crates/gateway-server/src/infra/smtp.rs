//! Unified SMTP delivery adapter (pure-std `curl` transport behind [`SmtpTransport`]).
//!
//! Centralizes RFC 5322 message formatting, CRLF header-injection sanitization,
//! and TLS/SMTPS transport selection for both registration verification codes and
//! console SMTP connectivity tests.

use std::io::Write;
use std::process::{Command, Stdio};

/// SMTP server and authentication parameters.
#[derive(Debug, Clone)]
pub struct SmtpConfig<'a> {
    pub host: &'a str,
    pub port: u16,
    pub use_tls: bool,
    pub username: &'a str,
    pub password: &'a str,
}

impl<'a> SmtpConfig<'a> {
    pub fn scheme(&self) -> &'static str {
        if self.use_tls && self.port == 465 {
            "smtps"
        } else {
            "smtp"
        }
    }

    pub fn url(&self) -> String {
        format!("{}://{}:{}", self.scheme(), self.host.trim(), self.port)
    }
}

/// Plain-text email message payload.
#[derive(Debug, Clone)]
pub struct SmtpMessage<'a> {
    pub from_name: &'a str,
    pub from_email: &'a str,
    pub to_email: &'a str,
    pub subject: &'a str,
    pub body: &'a str,
}

/// Abstract SMTP transport interface (Adapter pattern).
pub trait SmtpTransport {
    fn send(&self, cfg: &SmtpConfig<'_>, msg: &SmtpMessage<'_>) -> Result<(), String>;
}

/// Production SMTP transport backed by the system `curl` binary.
#[derive(Debug, Default, Clone, Copy)]
pub struct CurlSmtpTransport;

fn sanitize_header_value(raw: &str) -> String {
    raw.chars()
        .filter(|&c| c != '\r' && c != '\n')
        .collect::<String>()
        .trim()
        .to_string()
}

/// Format an RFC 5322 plain-text UTF-8 email payload with CRLF line endings.
pub fn format_rfc5322_message(msg: &SmtpMessage<'_>) -> String {
    let from_name = sanitize_header_value(msg.from_name);
    let from_email = sanitize_header_value(msg.from_email);
    let to_email = sanitize_header_value(msg.to_email);
    let subject = sanitize_header_value(msg.subject);
    let normalized_body = msg.body.replace("\r\n", "\n").replace('\n', "\r\n");

    let from_hdr = if from_name.is_empty() {
        format!("<{}>", from_email)
    } else {
        format!("{} <{}>", from_name, from_email)
    };
    format!(
        "From: {}\r\nTo: <{}>\r\nSubject: {}\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{}\r\n",
        from_hdr, to_email, subject, normalized_body
    )
}

impl SmtpTransport for CurlSmtpTransport {
    fn send(&self, cfg: &SmtpConfig<'_>, msg: &SmtpMessage<'_>) -> Result<(), String> {
        let from_email = sanitize_header_value(msg.from_email);
        let to_email = sanitize_header_value(msg.to_email);
        if cfg.host.trim().is_empty()
            || from_email.is_empty()
            || to_email.is_empty()
            || cfg.username.trim().is_empty()
            || cfg.password.is_empty()
        {
            return Err("SMTP credentials or recipients incomplete".to_string());
        }

        let url = cfg.url();
        let rfc5322 = format_rfc5322_message(msg);
        let mut cmd = Command::new("curl");
        cmd.arg("--silent")
            .arg("--show-error")
            .arg("--max-time")
            .arg("15")
            .arg("--url")
            .arg(&url)
            .arg("--mail-from")
            .arg(&from_email)
            .arg("--mail-rcpt")
            .arg(&to_email)
            .arg("--user")
            .arg(format!("{}:{}", cfg.username.trim(), cfg.password))
            .arg("--upload-file")
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if cfg.use_tls {
            cmd.arg("--ssl-reqd");
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("failed to spawn curl for SMTP: {}", e))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(rfc5322.as_bytes())
                .map_err(|e| format!("failed to write SMTP body: {}", e))?;
        }
        let output = child
            .wait_with_output()
            .map_err(|e| format!("failed to wait for curl SMTP: {}", e))?;
        if output.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            Err(format!("SMTP send failed: {}", stderr.trim()))
        }
    }
}

/// Convenience helper sending an email via the default [`CurlSmtpTransport`].
pub fn send_email(cfg: &SmtpConfig<'_>, msg: &SmtpMessage<'_>) -> Result<(), String> {
    CurlSmtpTransport.send(cfg, msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_smtps_for_port_465_with_tls_and_smtp_otherwise() {
        let smtps = SmtpConfig {
            host: "smtp.example.com",
            port: 465,
            use_tls: true,
            username: "u",
            password: "p",
        };
        assert_eq!(smtps.url(), "smtps://smtp.example.com:465");

        let starttls = SmtpConfig {
            host: "smtp.example.com",
            port: 587,
            use_tls: true,
            username: "u",
            password: "p",
        };
        assert_eq!(starttls.url(), "smtp://smtp.example.com:587");
    }

    #[test]
    fn formats_rfc5322_with_crlf_and_strips_header_injection() {
        let raw = format_rfc5322_message(&SmtpMessage {
            from_name: "Universal\r\nBcc: evil@attacker.com",
            from_email: "noreply@example.com",
            to_email: "user@example.com",
            subject: "Code\r\nInjected: yes",
            body: "Line 1\nLine 2",
        });
        assert!(raw.contains("From: UniversalBcc: evil@attacker.com <noreply@example.com>\r\n"));
        assert!(raw.contains("Subject: CodeInjected: yes\r\n"));
        assert!(raw.ends_with("\r\n\r\nLine 1\r\nLine 2\r\n"));
    }
}
