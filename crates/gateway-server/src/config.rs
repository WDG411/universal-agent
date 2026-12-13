//! Runtime configuration loaded from environment variables.
//! Supports `APP_GIT_SHA`, `APP_DEPLOYED_AT`, `APP_SECRET_KEY`, and `GATEWAY_LISTEN_ADDR`.

use std::collections::BTreeMap;
use std::env;
use std::fmt;

pub const DEFAULT_LISTEN_ADDR: &str = "0.0.0.0:8080";
pub const DEFAULT_JWT_TTL_SECS: u64 = 86_400;
pub const DEFAULT_GRACEFUL_SHUTDOWN_SECS: u64 = 5;
pub const MIN_SECRET_KEY_LEN: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    MissingSecretKey,
    WeakSecretKey(usize),
    InvalidListenAddr(String),
    InvalidNumericField { field: &'static str, value: String },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::MissingSecretKey => write!(f, "APP_SECRET_KEY is required"),
            ConfigError::WeakSecretKey(len) => write!(
                f,
                "APP_SECRET_KEY must be at least {} bytes, got {}",
                MIN_SECRET_KEY_LEN, len
            ),
            ConfigError::InvalidListenAddr(addr) => {
                write!(f, "GATEWAY_LISTEN_ADDR is invalid: '{}'", addr)
            }
            ConfigError::InvalidNumericField { field, value } => {
                write!(f, "invalid numeric value for {}: '{}'", field, value)
            }
        }
    }
}

impl std::error::Error for ConfigError {}

/// Gateway server configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayConfig {
    /// Target commit SHA injected at deploy time (`APP_GIT_SHA`).
    pub app_git_sha: Option<String>,
    /// ISO-8601 deployment timestamp (`APP_DEPLOYED_AT`).
    pub app_deployed_at: Option<String>,
    /// Master secret key for JWT signing & SEC-01 reversible password storage (`APP_SECRET_KEY`).
    pub app_secret_key: String,
    /// Socket address to bind HTTP server (`GATEWAY_LISTEN_ADDR`).
    pub gateway_listen_addr: String,
    /// Optional webhook shared secret for Android release notifications (`ANDROID_WEBHOOK_SECRET`).
    pub android_webhook_secret: Option<String>,
    /// Active key version for SEC-01 reversible password encryption (`APP_SECRET_KEY_VERSION`).
    pub active_key_version: u16,
    /// JWT token lifetime in seconds (`JWT_TTL_SECS`).
    pub jwt_ttl_secs: u64,
    /// Graceful shutdown deadline in seconds (`GRACEFUL_SHUTDOWN_SECS`, default 5s per deploy-contract).
    pub graceful_shutdown_secs: u64,
}

impl GatewayConfig {
    /// Load configuration from process environment variables.
    pub fn from_env() -> Result<Self, ConfigError> {
        let map: BTreeMap<String, String> = env::vars().collect();
        Self::from_map(&map)
    }

    /// Load configuration from a key-value map (deterministic for unit tests).
    pub fn from_map(vars: &BTreeMap<String, String>) -> Result<Self, ConfigError> {
        let get_non_empty = |k: &str| -> Option<String> {
            vars.get(k)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };

        let app_git_sha = get_non_empty("APP_GIT_SHA");
        let app_deployed_at = get_non_empty("APP_DEPLOYED_AT");
        let app_secret_key = get_non_empty("APP_SECRET_KEY").ok_or(ConfigError::MissingSecretKey)?;
        let gateway_listen_addr =
            get_non_empty("GATEWAY_LISTEN_ADDR").unwrap_or_else(|| DEFAULT_LISTEN_ADDR.to_string());
        let android_webhook_secret = get_non_empty("ANDROID_WEBHOOK_SECRET");

        let active_key_version = match get_non_empty("APP_SECRET_KEY_VERSION") {
            Some(v) => v.parse::<u16>().map_err(|_| ConfigError::InvalidNumericField {
                field: "APP_SECRET_KEY_VERSION",
                value: v,
            })?,
            None => 1,
        };

        let jwt_ttl_secs = match get_non_empty("JWT_TTL_SECS") {
            Some(v) => v.parse::<u64>().map_err(|_| ConfigError::InvalidNumericField {
                field: "JWT_TTL_SECS",
                value: v,
            })?,
            None => DEFAULT_JWT_TTL_SECS,
        };

        let graceful_shutdown_secs = match get_non_empty("GRACEFUL_SHUTDOWN_SECS") {
            Some(v) => v.parse::<u64>().map_err(|_| ConfigError::InvalidNumericField {
                field: "GRACEFUL_SHUTDOWN_SECS",
                value: v,
            })?,
            None => DEFAULT_GRACEFUL_SHUTDOWN_SECS,
        };

        let cfg = Self {
            app_git_sha,
            app_deployed_at,
            app_secret_key,
            gateway_listen_addr,
            android_webhook_secret,
            active_key_version,
            jwt_ttl_secs,
            graceful_shutdown_secs,
        };
        cfg.validate()?;
        Ok(cfg)
    }

    /// Validate security and networking invariants.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.app_secret_key.len() < MIN_SECRET_KEY_LEN {
            return Err(ConfigError::WeakSecretKey(self.app_secret_key.len()));
        }
        if !self.gateway_listen_addr.contains(':') {
            return Err(ConfigError::InvalidListenAddr(
                self.gateway_listen_addr.clone(),
            ));
        }
        let mut parts = self.gateway_listen_addr.rsplitn(2, ':');
        let port_str = parts.next().unwrap_or("");
        let host_str = parts.next().unwrap_or("");
        if host_str.is_empty() || port_str.parse::<u16>().is_err() {
            return Err(ConfigError::InvalidListenAddr(
                self.gateway_listen_addr.clone(),
            ));
        }
        Ok(())
    }

    /// Build a test-friendly configuration with deterministic values.
    pub fn for_test() -> Self {
        Self {
            app_git_sha: Some("deadbeef1234".to_string()),
            app_deployed_at: Some("2026-12-12T12:00:00Z".to_string()),
            app_secret_key: "test-master-secret-key-32bytes!!".to_string(),
            gateway_listen_addr: "127.0.0.1:18080".to_string(),
            android_webhook_secret: Some("android-webhook-secret-token".to_string()),
            active_key_version: 1,
            jwt_ttl_secs: 3600,
            graceful_shutdown_secs: 5,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_defaults_and_required_fields() {
        let mut vars = BTreeMap::new();
        vars.insert(
            "APP_SECRET_KEY".to_string(),
            "super-secret-production-key-01".to_string(),
        );
        vars.insert("APP_GIT_SHA".to_string(), "abc1234".to_string());
        vars.insert(
            "APP_DEPLOYED_AT".to_string(),
            "2026-12-12T00:00:00Z".to_string(),
        );
        let cfg = GatewayConfig::from_map(&vars).expect("valid config");
        assert_eq!(cfg.app_git_sha.as_deref(), Some("abc1234"));
        assert_eq!(
            cfg.app_deployed_at.as_deref(),
            Some("2026-12-12T00:00:00Z")
        );
        assert_eq!(cfg.gateway_listen_addr, DEFAULT_LISTEN_ADDR);
        assert_eq!(cfg.active_key_version, 1);
        assert_eq!(cfg.graceful_shutdown_secs, 5);
    }

    #[test]
    fn rejects_missing_or_weak_secret_and_bad_addr() {
        let empty = BTreeMap::new();
        assert_eq!(
            GatewayConfig::from_map(&empty),
            Err(ConfigError::MissingSecretKey)
        );

        let mut weak = BTreeMap::new();
        weak.insert("APP_SECRET_KEY".to_string(), "short".to_string());
        assert_eq!(
            GatewayConfig::from_map(&weak),
            Err(ConfigError::WeakSecretKey(5))
        );

        let mut bad_addr = BTreeMap::new();
        bad_addr.insert(
            "APP_SECRET_KEY".to_string(),
            "valid-secret-key-length-16+".to_string(),
        );
        bad_addr.insert("GATEWAY_LISTEN_ADDR".to_string(), "not-a-host".to_string());
        assert!(matches!(
            GatewayConfig::from_map(&bad_addr),
            Err(ConfigError::InvalidListenAddr(_))
        ));
    }
}
