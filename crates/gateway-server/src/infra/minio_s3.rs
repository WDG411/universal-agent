//! Production async MinIO / S3-compatible object storage client using `reqwest::Client`
//! and standard AWS Signature Version 4 (`AWS4-HMAC-SHA256`) request signing.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::{Client, Method, Response};

use crate::crypto::{hex_encode, hmac_sha256, sha256};
use crate::mq::MinioClient;

const DEFAULT_TIMEOUT_SECS: u64 = 15;
const AWS_SERVICE_S3: &str = "s3";

/// Production MinIO / S3 client backed by a persistent async `reqwest::Client` pool
/// and AWS SigV4 (`AWS4-HMAC-SHA256`) authentication.
#[derive(Clone)]
pub struct MinioS3Client {
    http: Client,
    endpoint: String,
    host: String,
    access_key: String,
    secret_key: String,
    region: String,
}

impl MinioS3Client {
    /// Create a new `MinioS3Client` with a 15-second request timeout and persistent HTTP pool.
    pub fn new(
        endpoint: impl Into<String>,
        access_key: impl Into<String>,
        secret_key: impl Into<String>,
        region: impl Into<String>,
    ) -> Self {
        let endpoint = normalize_endpoint(&endpoint.into());
        let host = extract_host(&endpoint);
        let region_raw = region.into();
        let region = if region_raw.trim().is_empty() {
            "us-east-1".to_string()
        } else {
            region_raw.trim().to_string()
        };

        let http = Client::builder()
            .timeout(Duration::from_secs(DEFAULT_TIMEOUT_SECS))
            .build()
            .unwrap_or_else(|_| Client::new());

        Self {
            http,
            endpoint,
            host,
            access_key: access_key.into(),
            secret_key: secret_key.into(),
            region,
        }
    }

    /// Ensure that `bucket` exists (`HEAD /<bucket>`; if 404 then `PUT /<bucket>`, treating 409 as Ok).
    pub async fn ensure_bucket(&self, bucket: &str) -> Result<(), String> {
        let bucket = bucket.trim().trim_matches('/');
        if bucket.is_empty() {
            return Err("bucket name must not be empty".to_string());
        }
        let path = format!("/{}", bucket);

        let head_resp = self
            .send_signed(Method::HEAD, &path, "", None, &[])
            .await?;
        let head_status = head_resp.status().as_u16();
        if (200..300).contains(&head_status) {
            return Ok(());
        }
        if head_status != 404 {
            let body = head_resp.text().await.unwrap_or_default();
            return Err(format!(
                "HEAD {} failed with status {}: {}",
                path, head_status, body
            ));
        }

        let put_resp = self.send_signed(Method::PUT, &path, "", None, &[]).await?;
        let put_status = put_resp.status().as_u16();
        if (200..300).contains(&put_status) || put_status == 409 {
            return Ok(());
        }
        let body = put_resp.text().await.unwrap_or_default();
        Err(format!(
            "PUT {} failed with status {}: {}",
            path, put_status, body
        ))
    }

    /// Upload an object to `bucket/key` with the given `content_type` and raw `bytes`.
    pub async fn put_object(
        &self,
        bucket: &str,
        key: &str,
        content_type: &str,
        bytes: &[u8],
    ) -> Result<(), String> {
        let path = object_path(bucket, key)?;
        let ct = if content_type.trim().is_empty() {
            "application/octet-stream"
        } else {
            content_type
        };
        let resp = self
            .send_signed(Method::PUT, &path, "", Some(ct), bytes)
            .await?;
        let status = resp.status().as_u16();
        if (200..300).contains(&status) {
            Ok(())
        } else {
            let body = resp.text().await.unwrap_or_default();
            Err(format!(
                "PUT {} failed with status {}: {}",
                path, status, body
            ))
        }
    }

    /// Download an object from `bucket/key`.
    pub async fn get_object(&self, bucket: &str, key: &str) -> Result<Vec<u8>, String> {
        let path = object_path(bucket, key)?;
        let resp = self.send_signed(Method::GET, &path, "", None, &[]).await?;
        let status = resp.status().as_u16();
        if (200..300).contains(&status) {
            resp.bytes()
                .await
                .map(|b| b.to_vec())
                .map_err(|e| format!("failed reading response body for GET {}: {}", path, e))
        } else {
            let body = resp.text().await.unwrap_or_default();
            Err(format!(
                "GET {} failed with status {}: {}",
                path, status, body
            ))
        }
    }

    /// Delete an object at `bucket/key`. Returns `Ok(true)` on 2xx and `Ok(false)` on 404.
    pub async fn delete_object(&self, bucket: &str, key: &str) -> Result<bool, String> {
        let path = object_path(bucket, key)?;
        let resp = self
            .send_signed(Method::DELETE, &path, "", None, &[])
            .await?;
        let status = resp.status().as_u16();
        if (200..300).contains(&status) {
            Ok(true)
        } else if status == 404 {
            Ok(false)
        } else {
            let body = resp.text().await.unwrap_or_default();
            Err(format!(
                "DELETE {} failed with status {}: {}",
                path, status, body
            ))
        }
    }

    /// Delete multiple objects under `bucket`, returning the count of objects actually deleted.
    pub async fn delete_objects(&self, bucket: &str, keys: &[String]) -> Result<usize, String> {
        let mut deleted = 0usize;
        for key in keys {
            if self.delete_object(bucket, key).await? {
                deleted += 1;
            }
        }
        Ok(deleted)
    }

    /// Probe `/minio/health/live` asynchronously.
    pub async fn health_check(&self) -> Result<(), String> {
        let url = format!("{}/minio/health/live", self.endpoint);
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("minio health check failed ({}): {}", url, e))?;
        let status = resp.status().as_u16();
        if (200..300).contains(&status) {
            Ok(())
        } else {
            let body = resp.text().await.unwrap_or_default();
            Err(format!(
                "minio health check returned status {}: {}",
                status, body
            ))
        }
    }

    async fn send_signed(
        &self,
        method: Method,
        raw_path: &str,
        raw_query: &str,
        content_type: Option<&str>,
        payload: &[u8],
    ) -> Result<Response, String> {
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let (amz_date, date_stamp) = unix_secs_to_amz_timestamps(now_secs);

        let canonical_uri = encode_s3_uri(raw_path);
        let canonical_query = canonicalize_query(raw_query);
        let payload_hash = hex_encode(&sha256(payload));

        let auth_header = build_sigv4_authorization(
            method.as_str(),
            &canonical_uri,
            &canonical_query,
            &self.host,
            &amz_date,
            &date_stamp,
            &self.region,
            &self.access_key,
            &self.secret_key,
            &payload_hash,
        );

        let url = if canonical_query.is_empty() {
            format!("{}{}", self.endpoint, canonical_uri)
        } else {
            format!("{}{}?{}", self.endpoint, canonical_uri, canonical_query)
        };

        let mut req = self
            .http
            .request(method.clone(), &url)
            .header("host", &self.host)
            .header("x-amz-content-sha256", &payload_hash)
            .header("x-amz-date", &amz_date)
            .header("authorization", auth_header);

        if let Some(ct) = content_type {
            req = req.header("content-type", ct);
        }

        if !payload.is_empty() {
            req = req.body(payload.to_vec());
        }

        req.send()
            .await
            .map_err(|e| format!("S3 {} {} request failed: {}", method, url, e))
    }
}

#[async_trait::async_trait]
impl MinioClient for MinioS3Client {
    async fn delete_objects(&self, bucket: &str, keys: &[String]) -> Result<usize, String> {
        MinioS3Client::delete_objects(self, bucket, keys).await
    }

    async fn health_check(&self) -> Result<(), String> {
        MinioS3Client::health_check(self).await
    }
}

// ============================================================================
// AWS Signature Version 4 (AWS4-HMAC-SHA256) Helpers
// ============================================================================

fn normalize_endpoint(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{}", trimmed)
    }
}

fn extract_host(endpoint: &str) -> String {
    let is_https = endpoint.starts_with("https://");
    let without_scheme = endpoint
        .strip_prefix("https://")
        .or_else(|| endpoint.strip_prefix("http://"))
        .unwrap_or(endpoint);
    let authority = without_scheme
        .split('/')
        .next()
        .unwrap_or(without_scheme);
    if is_https {
        authority
            .strip_suffix(":443")
            .unwrap_or(authority)
            .to_string()
    } else {
        authority
            .strip_suffix(":80")
            .unwrap_or(authority)
            .to_string()
    }
}

fn object_path(bucket: &str, key: &str) -> Result<String, String> {
    let b = bucket.trim().trim_matches('/');
    let k = key.trim_start_matches('/');
    if b.is_empty() {
        return Err("bucket name must not be empty".to_string());
    }
    if k.is_empty() {
        return Err("object key must not be empty".to_string());
    }
    Ok(format!("/{}/{}", b, k))
}

/// Convert UNIX epoch seconds into `(amz_date, date_stamp)` in UTC:
/// `amz_date` = `YYYYMMDDTHHMMSSZ`, `date_stamp` = `YYYYMMDD`.
pub(crate) fn unix_secs_to_amz_timestamps(secs: u64) -> (String, String) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    // Howard Hinnant's civil-from-days algorithm (Gregorian calendar, days since 1970-01-01).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };

    let date_stamp = format!("{:04}{:02}{:02}", year, m, d);
    let amz_date = format!("{}T{:02}{:02}{:02}Z", date_stamp, hour, minute, second);
    (amz_date, date_stamp)
}

/// Percent-encode a single URI component per RFC 3986 unreserved set (`A-Z a-z 0-9 - _ . ~`).
pub(crate) fn percent_encode_component(input: &str) -> String {
    const HEX_UPPER: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        let unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if unreserved {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX_UPPER[(b >> 4) as usize] as char);
            out.push(HEX_UPPER[(b & 0x0f) as usize] as char);
        }
    }
    out
}

/// Percent-encode each path segment while preserving `/` delimiters.
pub(crate) fn encode_s3_uri(raw_path: &str) -> String {
    if raw_path.is_empty() || raw_path == "/" {
        return "/".to_string();
    }
    let normalized = if raw_path.starts_with('/') {
        raw_path.to_string()
    } else {
        format!("/{}", raw_path)
    };
    normalized
        .split('/')
        .map(percent_encode_component)
        .collect::<Vec<_>>()
        .join("/")
}

/// Canonicalize a query string by sorting percent-encoded `(key, value)` pairs.
pub(crate) fn canonicalize_query(raw_query: &str) -> String {
    let trimmed = raw_query.trim_start_matches('?');
    if trimmed.is_empty() {
        return String::new();
    }
    let mut pairs: Vec<(String, String)> = trimmed
        .split('&')
        .filter(|s| !s.is_empty())
        .map(|part| match part.split_once('=') {
            Some((k, v)) => (percent_encode_component(k), percent_encode_component(v)),
            None => (percent_encode_component(part), String::new()),
        })
        .collect();
    pairs.sort();
    pairs
        .into_iter()
        .map(|(k, v)| format!("{}={}", k, v))
        .collect::<Vec<_>>()
        .join("&")
}

/// Derive the AWS SigV4 signing key via HMAC chain:
/// `AWS4<secret> -> date -> region -> service -> aws4_request`.
pub(crate) fn derive_signing_key(
    secret_key: &str,
    date_stamp: &str,
    region: &str,
    service: &str,
) -> [u8; 32] {
    let mut k_secret = Vec::with_capacity(4 + secret_key.len());
    k_secret.extend_from_slice(b"AWS4");
    k_secret.extend_from_slice(secret_key.as_bytes());
    let k_date = hmac_sha256(&k_secret, date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    hmac_sha256(&k_service, b"aws4_request")
}

/// Build the canonical request string for SigV4 signing.
pub(crate) fn build_canonical_request(
    method: &str,
    canonical_uri: &str,
    canonical_query: &str,
    host: &str,
    payload_hash: &str,
    amz_date: &str,
) -> (String, &'static str) {
    let signed_headers = "host;x-amz-content-sha256;x-amz-date";
    let canonical_headers = format!(
        "host:{}\nx-amz-content-sha256:{}\nx-amz-date:{}\n",
        host.trim(),
        payload_hash,
        amz_date
    );
    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        method, canonical_uri, canonical_query, canonical_headers, signed_headers, payload_hash
    );
    (canonical_request, signed_headers)
}

#[allow(clippy::too_many_arguments)]
fn build_sigv4_authorization(
    method: &str,
    canonical_uri: &str,
    canonical_query: &str,
    host: &str,
    amz_date: &str,
    date_stamp: &str,
    region: &str,
    access_key: &str,
    secret_key: &str,
    payload_hash: &str,
) -> String {
    let (canonical_request, signed_headers) = build_canonical_request(
        method,
        canonical_uri,
        canonical_query,
        host,
        payload_hash,
        amz_date,
    );
    let credential_scope = format!("{}/{}/{}/aws4_request", date_stamp, region, AWS_SERVICE_S3);
    let canonical_request_hash = hex_encode(&sha256(canonical_request.as_bytes()));
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{}\n{}\n{}",
        amz_date, credential_scope, canonical_request_hash
    );

    let signing_key = derive_signing_key(secret_key, date_stamp, region, AWS_SERVICE_S3);
    let signature = hex_encode(&hmac_sha256(&signing_key, string_to_sign.as_bytes()));

    format!(
        "AWS4-HMAC-SHA256 Credential={}/{}, SignedHeaders={}, Signature={}",
        access_key, credential_scope, signed_headers, signature
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_utc_timestamp_conversion() {
        assert_eq!(
            unix_secs_to_amz_timestamps(0),
            ("19700101T000000Z".to_string(), "19700101".to_string())
        );
        // 2013-05-24T00:00:00Z
        assert_eq!(
            unix_secs_to_amz_timestamps(1_369_353_600),
            ("20130524T000000Z".to_string(), "20130524".to_string())
        );
        // Leap day: 2024-02-29T23:59:59Z
        assert_eq!(
            unix_secs_to_amz_timestamps(1_709_251_199),
            ("20240229T235959Z".to_string(), "20240229".to_string())
        );
    }

    #[test]
    fn test_sigv4_signing_key_derivation_and_canonical_request() {
        let secret = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";
        let date = "20130524";
        let region = "us-east-1";

        // Verify HMAC chain step by step
        let derived = derive_signing_key(secret, date, region, "s3");
        let k_date = hmac_sha256(format!("AWS4{}", secret).as_bytes(), date.as_bytes());
        let k_region = hmac_sha256(&k_date, region.as_bytes());
        let k_service = hmac_sha256(&k_region, b"s3");
        let expected_key = hmac_sha256(&k_service, b"aws4_request");
        assert_eq!(derived, expected_key);

        // Verify canonical URI encoding preserves `/` and encodes spaces/UTF-8
        let encoded_uri = encode_s3_uri("/my-bucket/docs/hello world/测试.pdf");
        assert_eq!(
            encoded_uri,
            "/my-bucket/docs/hello%20world/%E6%B5%8B%E8%AF%95.pdf"
        );

        // Verify canonical query sorting
        assert_eq!(canonicalize_query("b=2&a=1&a=0"), "a=0&a=1&b=2");

        // Verify canonical request structure & signed headers ordering
        let empty_payload_hash = hex_encode(&sha256(b""));
        assert_eq!(
            empty_payload_hash,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let (canonical_req, signed_headers) = build_canonical_request(
            "GET",
            "/test-bucket/test.txt",
            "",
            "127.0.0.1:9000",
            &empty_payload_hash,
            "20130524T000000Z",
        );
        assert_eq!(signed_headers, "host;x-amz-content-sha256;x-amz-date");
        let expected_req = concat!(
            "GET\n",
            "/test-bucket/test.txt\n",
            "\n",
            "host:127.0.0.1:9000\n",
            "x-amz-content-sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\n",
            "x-amz-date:20130524T000000Z\n",
            "\n",
            "host;x-amz-content-sha256;x-amz-date\n",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(canonical_req, expected_req);

        // Verify Authorization header format
        let auth = build_sigv4_authorization(
            "GET",
            "/test-bucket/test.txt",
            "",
            "127.0.0.1:9000",
            "20130524T000000Z",
            date,
            region,
            "AKIAIOSFODNN7EXAMPLE",
            secret,
            &empty_payload_hash,
        );
        assert!(auth.starts_with(
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature="
        ));
        let sig = auth.rsplit("Signature=").next().unwrap_or("");
        assert_eq!(sig.len(), 64);
    }
}
