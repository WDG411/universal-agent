//! Android release webhook ingestion (`X-Webhook-Secret` + trusted GitHub HTTPS domain check),
//! latest version lookup, and `EventStreamHub` broadcast on new releases.

use std::fmt;
use std::sync::{Arc, RwLock};

use crate::crypto::{constant_time_eq, unix_now_secs};
use crate::json::json_string;
use crate::streams::EventStreamHub;

/// Trusted GitHub release download hosts (exact host match, HTTPS only).
pub const TRUSTED_GITHUB_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "raw.githubusercontent.com",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AndroidRelease {
    pub version: String,
    pub version_code: u64,
    pub download_url: String,
    pub sha256: String,
    pub release_notes: String,
    pub published_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateError {
    WebhookDisabled,
    UnauthorizedSecret,
    UntrustedDownloadUrl(String),
    InvalidPayload(String),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UpdateError::WebhookDisabled => write!(f, "android release webhook is not configured"),
            UpdateError::UnauthorizedSecret => write!(f, "invalid X-Webhook-Secret"),
            UpdateError::UntrustedDownloadUrl(u) => {
                write!(f, "untrusted download URL (must be trusted GitHub HTTPS): {}", u)
            }
            UpdateError::InvalidPayload(m) => write!(f, "invalid release payload: {}", m),
        }
    }
}

impl std::error::Error for UpdateError {}

/// Validate that `url` uses `https://`, contains no userinfo `@` spoofing,
/// and targets one of [`TRUSTED_GITHUB_HOSTS`].
pub fn validate_trusted_github_https_url(url: &str) -> Result<(), UpdateError> {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .ok_or_else(|| UpdateError::UntrustedDownloadUrl(trimmed.to_string()))?;

    let authority_end = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return Err(UpdateError::UntrustedDownloadUrl(trimmed.to_string()));
    }
    // Strip optional :443 port only
    let host = match authority.split_once(':') {
        Some((h, "443")) => h,
        Some(_) => return Err(UpdateError::UntrustedDownloadUrl(trimmed.to_string())),
        None => authority,
    };
    let host_lc = host.to_ascii_lowercase();
    if !TRUSTED_GITHUB_HOSTS.contains(&host_lc.as_str()) {
        return Err(UpdateError::UntrustedDownloadUrl(trimmed.to_string()));
    }
    if authority_end >= rest.len() || rest.len() - authority_end <= 1 {
        return Err(UpdateError::UntrustedDownloadUrl(trimmed.to_string()));
    }
    Ok(())
}

/// Persistence abstraction for Android release metadata.
pub trait ReleaseStore: Send + Sync {
    fn save_release(&self, release: AndroidRelease);
    fn latest_release(&self) -> Option<AndroidRelease>;
    fn list_releases(&self) -> Vec<AndroidRelease>;
}

pub struct InMemoryReleaseStore {
    releases: RwLock<Vec<AndroidRelease>>,
}

impl InMemoryReleaseStore {
    pub fn new() -> Self {
        Self {
            releases: RwLock::new(Vec::new()),
        }
    }
}

impl Default for InMemoryReleaseStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ReleaseStore for InMemoryReleaseStore {
    fn save_release(&self, release: AndroidRelease) {
        let mut guard = self.releases.write().unwrap_or_else(|e| e.into_inner());
        guard.retain(|r| r.version != release.version);
        guard.push(release);
        guard.sort_by(|a, b| {
            b.version_code
                .cmp(&a.version_code)
                .then(b.published_at.cmp(&a.published_at))
        });
    }

    fn latest_release(&self) -> Option<AndroidRelease> {
        self.releases
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .first()
            .cloned()
    }

    fn list_releases(&self) -> Vec<AndroidRelease> {
        self.releases
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

pub struct UpdateService {
    store: Arc<dyn ReleaseStore>,
    streams: Arc<EventStreamHub>,
    webhook_secret: Option<String>,
}

impl UpdateService {
    pub fn new(
        store: Arc<dyn ReleaseStore>,
        streams: Arc<EventStreamHub>,
        webhook_secret: Option<String>,
    ) -> Self {
        Self {
            store,
            streams,
            webhook_secret,
        }
    }

    /// Handle incoming Android release webhook:
    /// 1. Verify `X-Webhook-Secret` in constant time
    /// 2. Validate trusted GitHub HTTPS download URL & required metadata
    /// 3. Store release and publish `android_release` event to `EventStreamHub`
    pub async fn ingest_android_webhook(
        &self,
        provided_secret: Option<&str>,
        version: &str,
        version_code: u64,
        download_url: &str,
        sha256: &str,
        release_notes: &str,
    ) -> Result<AndroidRelease, UpdateError> {
        let expected_secret = self
            .webhook_secret
            .as_deref()
            .ok_or(UpdateError::WebhookDisabled)?;
        let provided = provided_secret.ok_or(UpdateError::UnauthorizedSecret)?;
        if !constant_time_eq(expected_secret.as_bytes(), provided.as_bytes()) {
            return Err(UpdateError::UnauthorizedSecret);
        }

        let version = version.trim();
        if version.is_empty() || version_code == 0 {
            return Err(UpdateError::InvalidPayload(
                "version and positive version_code are required".to_string(),
            ));
        }
        validate_trusted_github_https_url(download_url)?;
        let sha256 = sha256.trim();
        if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(UpdateError::InvalidPayload(
                "sha256 must be a 64-character hex digest".to_string(),
            ));
        }

        let release = AndroidRelease {
            version: version.to_string(),
            version_code,
            download_url: download_url.trim().to_string(),
            sha256: sha256.to_ascii_lowercase(),
            release_notes: release_notes.to_string(),
            published_at: unix_now_secs(),
        };
        self.store.save_release(release.clone());

        let payload = format!(
            r#"{{"version":{},"version_code":{},"download_url":{},"sha256":{},"published_at":{}}}"#,
            json_string(&release.version),
            release.version_code,
            json_string(&release.download_url),
            json_string(&release.sha256),
            release.published_at,
        );
        let _ = self.streams.publish_android_release(payload).await;

        Ok(release)
    }

    pub fn latest_release(&self) -> Option<AndroidRelease> {
        self.store.latest_release()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::streams::{EventKind, InMemoryRedisStreamBackend};

    #[tokio::test]
    async fn webhook_validates_secret_and_trusted_github_url_and_emits_stream_event() {
        let streams = Arc::new(EventStreamHub::new(
            Arc::new(InMemoryRedisStreamBackend::new()),
            100,
        ));
        let svc = UpdateService::new(
            Arc::new(InMemoryReleaseStore::new()),
            streams.clone(),
            Some("whsec_android_2026".to_string()),
        );
        let good_sha = "a".repeat(64);

        // Wrong secret rejected
        assert_eq!(
            svc.ingest_android_webhook(
                Some("wrong"),
                "2.1.0",
                210,
                "https://github.com/org/repo/releases/download/v2.1.0/app.apk",
                &good_sha,
                "notes",
            )
            .await,
            Err(UpdateError::UnauthorizedSecret)
        );

        // Untrusted / HTTP / spoofed domains rejected
        for bad_url in [
            "http://github.com/org/repo/app.apk",
            "https://github.com.evil.com/app.apk",
            "https://evil.com@github.com/app.apk",
            "https://cdn.untrusted.example/app.apk",
        ] {
            assert!(matches!(
                svc.ingest_android_webhook(
                    Some("whsec_android_2026"),
                    "2.1.0",
                    210,
                    bad_url,
                    &good_sha,
                    "notes",
                )
                .await,
                Err(UpdateError::UntrustedDownloadUrl(_))
            ));
        }

        // Valid GitHub release succeeds & emits android_release event
        let rel = svc
            .ingest_android_webhook(
                Some("whsec_android_2026"),
                "2.1.0",
                210,
                "https://github.com/agent-react/android/releases/download/v2.1.0/app-release.apk",
                &good_sha,
                "Added offline cache",
            )
            .await
            .expect("valid webhook");
        assert_eq!(svc.latest_release(), Some(rel));

        let events = streams
            .replay_from(EventStreamHub::STREAM_SYSTEM_UPDATES, None, 10)
            .await
            .unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event, EventKind::AndroidRelease);
        assert!(events[0].data_json.contains("2.1.0"));
    }
}
