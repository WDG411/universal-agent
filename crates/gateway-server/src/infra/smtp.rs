//! Unified async SMTP delivery adapter (native `lettre` `AsyncSmtpTransport` behind [`SmtpTransport`]).
//!
//! Centralizes RFC 5322 message formatting, CRLF header-injection sanitization,
//! and TLS/SMTPS transport selection for both registration verification codes and
//! console SMTP connectivity tests.

use std::time::Duration;

use lettre::message::{header::ContentType, Mailbox};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{Address, AsyncSmtpTransport, AsyncTransport as _, Message, Tokio1Executor};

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

/// Abstract async SMTP transport interface (Adapter pattern).
#[async_trait::async_trait]
pub trait SmtpTransport: Send + Sync {
    async fn send(&self, cfg: &SmtpConfig<'_>, msg: &SmtpMessage<'_>) -> Result<(), String>;
}

/// Production async SMTP transport backed by native `lettre` (`tokio1-rustls-tls`).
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

#[async_trait::async_trait]
impl SmtpTransport for CurlSmtpTransport {
    async fn send(&self, cfg: &SmtpConfig<'_>, msg: &SmtpMessage<'_>) -> Result<(), String> {
        let from_email = sanitize_header_value(msg.from_email);
        let to_email = sanitize_header_value(msg.to_email);
        let host = cfg.host.trim();
        if host.is_empty()
            || from_email.is_empty()
            || to_email.is_empty()
            || cfg.username.trim().is_empty()
            || cfg.password.is_empty()
        {
            return Err("SMTP credentials or recipients incomplete".to_string());
        }

        let from_name = sanitize_header_value(msg.from_name);
        let subject = sanitize_header_value(msg.subject);
        let normalized_body = msg.body.replace("\r\n", "\n");

        let from_addr: Address = from_email
            .parse()
            .map_err(|e| format!("invalid SMTP from address: {}", e))?;
        let to_addr: Address = to_email
            .parse()
            .map_err(|e| format!("invalid SMTP to address: {}", e))?;

        let from_mailbox = Mailbox::new(
            if from_name.is_empty() {
                None
            } else {
                Some(from_name)
            },
            from_addr,
        );
        let to_mailbox = Mailbox::new(None, to_addr);

        let email = Message::builder()
            .from(from_mailbox)
            .to(to_mailbox)
            .subject(subject)
            .header(ContentType::TEXT_PLAIN)
            .body(normalized_body)
            .map_err(|e| format!("failed to build SMTP message: {}", e))?;

        let builder = if cfg.use_tls {
            if cfg.scheme() == "smtps" {
                AsyncSmtpTransport::<Tokio1Executor>::relay(host)
                    .map_err(|e| format!("failed to configure SMTPS transport: {}", e))?
            } else {
                AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host)
                    .map_err(|e| format!("failed to configure STARTTLS transport: {}", e))?
            }
        } else {
            AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host)
        };

        let transport = builder
            .port(cfg.port)
            .credentials(Credentials::new(
                cfg.username.trim().to_string(),
                cfg.password.to_string(),
            ))
            .timeout(Some(Duration::from_secs(15)))
            .build();

        transport
            .send(email)
            .await
            .map(|_| ())
            .map_err(|e| format!("SMTP send failed: {}", e))
    }
}

/// Convenience helper sending an email asynchronously via the default [`CurlSmtpTransport`].
pub async fn send_email(cfg: &SmtpConfig<'_>, msg: &SmtpMessage<'_>) -> Result<(), String> {
    CurlSmtpTransport.send(cfg, msg).await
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
