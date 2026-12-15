//! PostgreSQL repository and security validators for `system.app_releases`:
//! - Idempotent UPSERT by `(platform, version_code)`
//! - Latest release lookup & cross-version `mandatory` force-update evaluation
//! - HMAC-SHA256 webhook signature verification (constant-time + `±300s` replay protection)
//! - Trusted HTTPS download URL allowlist (4 GitHub domains + `gitee.com`).
//!
//! Pure standard library (zero external crates, rustc 1.63.0 compatible).

use crate::crypto::{constant_time_eq, hex_encode, hmac_sha256};
use crate::pg::{PgClient, PgRow};

/// Trusted release download hosts (exact host match only; HTTPS required).
pub const TRUSTED_RELEASE_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "raw.githubusercontent.com",
    "gitee.com",
];

/// Maximum allowed clock skew (in seconds) for webhook replay protection (`±300s`).
pub const WEBHOOK_MAX_SKEW_SECS: u64 = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppReleaseRecord {
    pub id: String,
    pub platform: String,
    pub version: String,
    pub version_code: i32,
    pub download_url: String,
    pub sha256: Option<String>,
    pub release_notes: String,
    pub mandatory: bool,
    pub published_at: u64,
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertReleaseInput {
    pub platform: String,
    pub version: String,
    pub version_code: i32,
    pub download_url: String,
    pub sha256: String,
    pub release_notes: String,
    pub mandatory: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateCheckResult {
    pub update_available: bool,
    pub force_update: bool,
    pub latest: Option<AppReleaseRecord>,
}

// ============================================================================
// Security Validators (Pure Functions)
// ============================================================================

/// Validate that a release download URL is `https://`, contains no userinfo `@` or `\` spoofing,
/// uses only the default HTTPS port (or explicit `:443`), has a non-empty path, and matches
/// one of the 4 trusted GitHub hosts or `gitee.com` exactly (no wildcard/suffix matching).
pub fn validate_release_download_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .ok_or_else(|| format!("UNTRUSTED_DOWNLOAD_URL: must use https:// ({})", trimmed))?;

    let authority_end = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return Err(format!(
            "UNTRUSTED_DOWNLOAD_URL: invalid authority ({})",
            trimmed
        ));
    }

    let host = match authority.split_once(':') {
        Some((h, "443")) => h,
        Some(_) => {
            return Err(format!(
                "UNTRUSTED_DOWNLOAD_URL: non-standard port rejected ({})",
                trimmed
            ))
        }
        None => authority,
    };

    let host_lc = host.to_ascii_lowercase();
    if !TRUSTED_RELEASE_HOSTS.contains(&host_lc.as_str()) {
        return Err(format!(
            "UNTRUSTED_DOWNLOAD_URL: host '{}' is not in allowlist",
            host_lc
        ));
    }

    if authority_end >= rest.len() || rest.len() - authority_end <= 1 {
        return Err(format!(
            "UNTRUSTED_DOWNLOAD_URL: download path is empty ({})",
            trimmed
        ));
    }

    Ok(())
}

/// Verify an incoming release webhook signature using HMAC-SHA256 with constant-time comparison
/// and `±300s` timestamp replay protection.
///
/// Expected signature format:
/// `X-Webhook-Signature-256: sha256=<hex(HMAC-SHA256(secret, "{timestamp}.{raw_body}"))>`
pub fn verify_webhook_signature(
    secret: &str,
    timestamp_header: &str,
    sig_header: &str,
    raw_body: &[u8],
    now_unix: u64,
) -> Result<(), String> {
    if secret.is_empty() {
        return Err("WEBHOOK_DISABLED: webhook secret is empty".to_string());
    }

    let ts_str = timestamp_header.trim();
    let ts: u64 = ts_str
        .parse()
        .map_err(|_| "INVALID_WEBHOOK_SECRET: invalid X-Webhook-Timestamp".to_string())?;

    let skew = if now_unix >= ts {
        now_unix - ts
    } else {
        ts - now_unix
    };
    if skew > WEBHOOK_MAX_SKEW_SECS {
        return Err(format!(
            "INVALID_WEBHOOK_SECRET: webhook timestamp outside +-{}s replay window",
            WEBHOOK_MAX_SKEW_SECS
        ));
    }

    let sig_hex = sig_header
        .trim()
        .strip_prefix("sha256=")
        .ok_or_else(|| "INVALID_WEBHOOK_SECRET: signature must start with sha256=".to_string())?;
    if sig_hex.len() != 64 || !sig_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("INVALID_WEBHOOK_SECRET: signature must be 64 hex chars".to_string());
    }

    let mut message = Vec::with_capacity(ts_str.len() + 1 + raw_body.len());
    message.extend_from_slice(ts_str.as_bytes());
    message.push(b'.');
    message.extend_from_slice(raw_body);

    let expected_hex = hex_encode(&hmac_sha256(secret.as_bytes(), &message));
    let provided_lc = sig_hex.to_ascii_lowercase();

    if !constant_time_eq(expected_hex.as_bytes(), provided_lc.as_bytes()) {
        return Err("INVALID_WEBHOOK_SECRET: HMAC-SHA256 signature mismatch".to_string());
    }

    Ok(())
}

/// Pure cross-version update policy evaluator.
///
/// Given all releases for a platform and the client's `current_version_code`:
/// - `update_available = true` iff `latest.version_code > current_version_code`.
/// - `force_update = true` iff `update_available` AND any release in `(current_version_code, latest.version_code]`
///   has `mandatory == true`.
pub fn evaluate_update_policy(
    releases: &[AppReleaseRecord],
    current_version_code: i32,
) -> UpdateCheckResult {
    let latest = match releases.iter().max_by(|a, b| {
        a.version_code
            .cmp(&b.version_code)
            .then(a.published_at.cmp(&b.published_at))
    }) {
        Some(r) => r.clone(),
        None => {
            return UpdateCheckResult {
                update_available: false,
                force_update: false,
                latest: None,
            }
        }
    };

    if latest.version_code <= current_version_code {
        return UpdateCheckResult {
            update_available: false,
            force_update: false,
            latest: Some(latest),
        };
    }

    let force_update = releases.iter().any(|r| {
        r.version_code > current_version_code
            && r.version_code <= latest.version_code
            && r.mandatory
    });

    UpdateCheckResult {
        update_available: true,
        force_update,
        latest: Some(latest),
    }
}

// ============================================================================
// system.app_releases PostgreSQL Operations
// ============================================================================

fn row_to_release(row: &PgRow) -> AppReleaseRecord {
    AppReleaseRecord {
        id: row.get_str("id"),
        platform: row.get_str("platform"),
        version: row.get_str("version"),
        version_code: row.get_i64("version_code").unwrap_or(0) as i32,
        download_url: row.get_str("download_url"),
        sha256: row
            .get("sha256")
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string()),
        release_notes: row.get_str("release_notes"),
        mandatory: row.get_bool("mandatory"),
        published_at: row.get_u64("published_epoch").unwrap_or(0),
        created_at: row.get_u64("created_epoch").unwrap_or(0),
    }
}

const UPSERT_RELEASE_SQL: &str =
    "INSERT INTO system.app_releases \
     (platform, version, version_code, download_url, sha256, release_notes, mandatory) \
     VALUES ($1, $2, $3, $4, $5, $6, $7) \
     ON CONFLICT (platform, version_code) DO UPDATE SET \
       version = EXCLUDED.version, \
       download_url = EXCLUDED.download_url, \
       sha256 = EXCLUDED.sha256, \
       release_notes = EXCLUDED.release_notes, \
       mandatory = EXCLUDED.mandatory, \
       published_at = now() \
     RETURNING id::text AS id, platform, version, version_code, download_url, sha256, \
     release_notes, mandatory, \
     EXTRACT(EPOCH FROM published_at)::bigint AS published_epoch, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch";

pub(crate) fn validate_upsert_release_input(
    input: &UpsertReleaseInput,
) -> Result<(String, String, i32, String, String, String, bool), String> {
    let platform = input.platform.trim().to_ascii_lowercase();
    if platform != "android" {
        return Err(format!("unsupported platform '{}' (expected android)", platform));
    }
    let version = input.version.trim();
    if version.is_empty() || version.chars().count() > 64 {
        return Err("version must be 1..=64 characters".to_string());
    }
    if input.version_code <= 0 {
        return Err("version_code must be greater than 0".to_string());
    }
    validate_release_download_url(&input.download_url)?;
    let sha256 = input.sha256.trim().to_ascii_lowercase();
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("sha256 must be a 64-character hex digest".to_string());
    }
    if input.release_notes.chars().count() > 4000 {
        return Err("release_notes exceeds maximum length of 4000".to_string());
    }
    Ok((
        platform,
        version.to_string(),
        input.version_code,
        input.download_url.trim().to_string(),
        sha256,
        input.release_notes.clone(),
        input.mandatory,
    ))
}

/// Idempotently upsert a release into `system.app_releases` keyed by `(platform, version_code)`.
pub async fn upsert_release(
    pg: &PgClient,
    input: &UpsertReleaseInput,
) -> Result<AppReleaseRecord, String> {
    let (platform, version, version_code, download_url, sha256, release_notes, mandatory) =
        validate_upsert_release_input(input)?;
    let rows = pg
        .query_params(
            UPSERT_RELEASE_SQL,
            &[
                &platform,
                &version,
                &version_code,
                &download_url,
                &sha256,
                &release_notes,
                &mandatory,
            ],
        )
        .await?;
    rows.first()
        .map(row_to_release)
        .ok_or_else(|| "upsert_release returned no row".to_string())
}

/// Fetch the latest release for `platform` ordered by `version_code DESC, published_at DESC`.
pub async fn get_latest_release(
    pg: &PgClient,
    platform: &str,
) -> Result<Option<AppReleaseRecord>, String> {
    let platform_clean = platform.trim().to_ascii_lowercase();
    let sql =
        "SELECT id::text AS id, platform, version, version_code, download_url, sha256, \
         release_notes, mandatory, \
         EXTRACT(EPOCH FROM published_at)::bigint AS published_epoch, \
         EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch \
         FROM system.app_releases \
         WHERE platform = $1 \
         ORDER BY version_code DESC, published_at DESC \
         LIMIT 1";
    let rows = pg.query_params(sql, &[&platform_clean]).await?;
    Ok(rows.first().map(row_to_release))
}

/// Check whether an update is available for `current_version_code` on `platform`,
/// including cross-version `mandatory` force-update detection over `(current, latest]`.
pub async fn check_update(
    pg: &PgClient,
    platform: &str,
    current_version_code: i32,
) -> Result<UpdateCheckResult, String> {
    let latest = match get_latest_release(pg, platform).await? {
        Some(r) => r,
        None => {
            return Ok(UpdateCheckResult {
                update_available: false,
                force_update: false,
                latest: None,
            })
        }
    };

    if latest.version_code <= current_version_code {
        return Ok(UpdateCheckResult {
            update_available: false,
            force_update: false,
            latest: Some(latest),
        });
    }

    let platform_clean = platform.trim().to_ascii_lowercase();
    let sql =
        "SELECT EXISTS ( \
           SELECT 1 FROM system.app_releases \
           WHERE platform = $1 \
             AND version_code > $2 \
             AND version_code <= $3 \
             AND mandatory = true \
         ) AS has_mandatory";
    let rows = pg
        .query_params(
            sql,
            &[&platform_clean, &current_version_code, &latest.version_code],
        )
        .await?;
    let force_update = rows
        .first()
        .map(|r| r.get_bool("has_mandatory"))
        .unwrap_or(false);

    Ok(UpdateCheckResult {
        update_available: true,
        force_update,
        latest: Some(latest),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sign_for_test(secret: &str, ts: u64, body: &[u8]) -> String {
        let mut msg = format!("{}.", ts).into_bytes();
        msg.extend_from_slice(body);
        format!("sha256={}", hex_encode(&hmac_sha256(secret.as_bytes(), &msg)))
    }

    #[test]
    fn webhook_signature_verifies_hmac_and_replay_window() {
        let secret = "whsec_prod_2026";
        let now = 1_765_000_000u64;
        let body = br#"{"version":"2.1.0","version_code":210}"#;

        let valid_sig = sign_for_test(secret, now - 30, body);
        assert!(verify_webhook_signature(secret, &(now - 30).to_string(), &valid_sig, body, now).is_ok());

        // Future within +300s allowed
        let future_ok_sig = sign_for_test(secret, now + 300, body);
        assert!(verify_webhook_signature(secret, &(now + 300).to_string(), &future_ok_sig, body, now).is_ok());

        // Replay outside +-300s rejected
        let expired_sig = sign_for_test(secret, now - 301, body);
        assert!(verify_webhook_signature(secret, &(now - 301).to_string(), &expired_sig, body, now).is_err());

        let too_future_sig = sign_for_test(secret, now + 301, body);
        assert!(verify_webhook_signature(secret, &(now + 301).to_string(), &too_future_sig, body, now).is_err());

        // Tampered body or wrong secret rejected
        assert!(verify_webhook_signature(secret, &(now - 30).to_string(), &valid_sig, b"{}", now).is_err());
        assert!(verify_webhook_signature("other_secret", &(now - 30).to_string(), &valid_sig, body, now).is_err());
        assert!(verify_webhook_signature("", &(now - 30).to_string(), &valid_sig, body, now).is_err());
    }

    #[test]
    fn release_download_url_allowlist_allows_github_and_gitee_and_blocks_others() {
        for good in [
            "https://github.com/org/repo/releases/download/v2.1.0/app.apk",
            "https://github.com:443/org/repo/releases/download/v2.1.0/app.apk",
            "https://objects.githubusercontent.com/github-production-release-asset/123",
            "https://release-assets.githubusercontent.com/assets/app.apk",
            "https://raw.githubusercontent.com/org/repo/main/app.apk",
            "https://gitee.com/org/repo/releases/download/v2.1.0/app.apk",
        ] {
            assert!(
                validate_release_download_url(good).is_ok(),
                "expected allowed URL: {}",
                good
            );
        }

        for bad in [
            "http://github.com/org/repo/app.apk",
            "http://gitee.com/org/repo/app.apk",
            "https://github.com.evil.com/org/repo/app.apk",
            "https://gitee.com.evil.com/org/repo/app.apk",
            "https://evil.com@github.com/org/repo/app.apk",
            "https://github.com:8443/org/repo/app.apk",
            "https://github.com/",
            "https://cdn.example.com/app.apk",
        ] {
            assert!(
                validate_release_download_url(bad).is_err(),
                "expected rejected URL: {}",
                bad
            );
        }
    }

    #[test]
    fn cross_version_mandatory_policy_forces_update_across_intermediate_release() {
        let mk = |vc: i32, mandatory: bool| AppReleaseRecord {
            id: format!("rel-{}", vc),
            platform: "android".to_string(),
            version: format!("2.0.{}", vc),
            version_code: vc,
            download_url: "https://gitee.com/org/repo/releases/download/v2/app.apk".to_string(),
            sha256: Some("a".repeat(64)),
            release_notes: String::new(),
            mandatory,
            published_at: vc as u64,
            created_at: vc as u64,
        };
        let releases = vec![mk(200, false), mk(205, true), mk(210, false)];

        // C=200 must force_update because intermediate v205 is mandatory=true
        let r200 = evaluate_update_policy(&releases, 200);
        assert!(r200.update_available);
        assert!(r200.force_update);
        assert_eq!(r200.latest.as_ref().unwrap().version_code, 210);

        // C=205 already past mandatory v205 => optional update to v210
        let r205 = evaluate_update_policy(&releases, 205);
        assert!(r205.update_available);
        assert!(!r205.force_update);

        // C=210 already on latest
        let r210 = evaluate_update_policy(&releases, 210);
        assert!(!r210.update_available);
        assert!(!r210.force_update);
    }

    #[test]
    fn upsert_release_sql_uses_idempotent_on_conflict_platform_version_code() {
        let input = UpsertReleaseInput {
            platform: "android".to_string(),
            version: "2.1.0".to_string(),
            version_code: 210,
            download_url: "https://gitee.com/org/repo/releases/download/v2.1.0/app.apk".to_string(),
            sha256: "A".repeat(64),
            release_notes: "Security fix".to_string(),
            mandatory: true,
        };
        let (platform, version, version_code, _url, sha256, _notes, mandatory) =
            validate_upsert_release_input(&input).expect("valid upsert input");
        assert!(UPSERT_RELEASE_SQL.contains("INSERT INTO system.app_releases"));
        assert!(UPSERT_RELEASE_SQL.contains("ON CONFLICT (platform, version_code) DO UPDATE"));
        assert!(UPSERT_RELEASE_SQL.contains("VALUES ($1, $2, $3, $4, $5, $6, $7)"));
        assert_eq!(platform, "android");
        assert_eq!(version, "2.1.0");
        assert_eq!(version_code, 210);
        assert_eq!(sha256, "a".repeat(64));
        assert!(mandatory);
    }
}
