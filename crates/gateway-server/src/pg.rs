//! Pooled PostgreSQL client backed by `r2d2` + `r2d2_postgres` + `postgres`
//! with SimpleQuery execution and safe SQL literal / bytea encoding helpers.

use std::fmt;
use std::time::Duration;

use postgres::{Config as PostgresConfig, NoTls, SimpleQueryMessage};
use r2d2::Pool;
use r2d2_postgres::PostgresConnectionManager;

use crate::crypto::hex_encode;

const DEFAULT_POOL_MAX_SIZE: u32 = 16;
const DEFAULT_CONNECTION_TIMEOUT_SECS: u64 = 5;
const DEFAULT_IDLE_TIMEOUT_SECS: u64 = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgConnConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub database: String,
}

impl PgConnConfig {
    /// Parse `postgres://user:pass@host:port/db` or `postgresql+psycopg://...`.
    pub fn from_url(url: &str) -> Result<Self, String> {
        let trimmed = url.trim();
        let rest = trimmed
            .strip_prefix("postgresql+psycopg://")
            .or_else(|| trimmed.strip_prefix("postgresql://"))
            .or_else(|| trimmed.strip_prefix("postgres://"))
            .ok_or_else(|| "unsupported postgres URL scheme".to_string())?;

        let (without_query, _) = rest.split_once('?').unwrap_or((rest, ""));
        let (authority, db_part) = without_query
            .split_once('/')
            .ok_or_else(|| "postgres URL missing database name".to_string())?;
        let database = percent_decode(db_part.trim());
        if database.is_empty() {
            return Err("postgres URL database is empty".to_string());
        }

        let (userinfo, hostport) = authority
            .rsplit_once('@')
            .ok_or_else(|| "postgres URL missing credentials".to_string())?;
        let (user_raw, pass_raw) = userinfo.split_once(':').unwrap_or((userinfo, ""));
        let user = percent_decode(user_raw);
        let password = percent_decode(pass_raw);

        let (host, port) = if let Some(stripped) = hostport.strip_prefix('[') {
            let (h, rem) = stripped
                .split_once(']')
                .ok_or_else(|| "invalid IPv6 host in postgres URL".to_string())?;
            let p = rem
                .strip_prefix(':')
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(5432);
            (h.to_string(), p)
        } else if let Some((h, p_str)) = hostport.rsplit_once(':') {
            let p = p_str
                .parse::<u16>()
                .map_err(|_| "invalid port in postgres URL".to_string())?;
            (h.to_string(), p)
        } else {
            (hostport.to_string(), 5432)
        };

        if host.is_empty() || user.is_empty() {
            return Err("postgres URL host or user is empty".to_string());
        }

        Ok(Self {
            host,
            port,
            user,
            password,
            database,
        })
    }

    fn to_postgres_config(&self) -> PostgresConfig {
        let mut cfg = PostgresConfig::new();
        cfg.host(&self.host)
            .port(self.port)
            .user(&self.user)
            .dbname(&self.database)
            .connect_timeout(Duration::from_secs(DEFAULT_CONNECTION_TIMEOUT_SECS));
        if !self.password.is_empty() {
            cfg.password(&self.password);
        }
        cfg
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// A single row returned by a PostgreSQL SimpleQuery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgRow {
    pub columns: Vec<String>,
    pub values: Vec<Option<String>>,
}

impl PgRow {
    pub fn get(&self, col: &str) -> Option<&str> {
        self.columns
            .iter()
            .position(|c| c == col)
            .and_then(|idx| self.values.get(idx))
            .and_then(|v| v.as_deref())
    }

    pub fn get_str(&self, col: &str) -> String {
        self.get(col).unwrap_or("").to_string()
    }

    pub fn get_bool(&self, col: &str) -> bool {
        matches!(self.get(col), Some("t") | Some("true") | Some("1"))
    }

    pub fn get_i64(&self, col: &str) -> Option<i64> {
        self.get(col).and_then(|s| s.parse::<i64>().ok())
    }

    pub fn get_u64(&self, col: &str) -> Option<u64> {
        self.get(col).and_then(|s| s.parse::<u64>().ok())
    }

    pub fn get_f64(&self, col: &str) -> Option<f64> {
        self.get(col).and_then(|s| s.parse::<f64>().ok())
    }
}

/// Safe SQL string literal quoting (`'...'` with `'` doubled and NUL stripped).
pub fn pg_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\0' {
            continue;
        }
        if ch == '\'' {
            out.push('\'');
            out.push('\'');
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

pub fn pg_opt_quote(s: Option<&str>) -> String {
    match s {
        Some(v) if !v.is_empty() => pg_quote(v),
        _ => "NULL".to_string(),
    }
}

/// Encode bytes as PostgreSQL hex bytea literal `'\x...'::bytea`.
pub fn pg_quote_bytea(bytes: &[u8]) -> String {
    format!("'\\x{}'::bytea", hex_encode(bytes))
}

/// Decode PostgreSQL hex bytea output (`\x...`) back into raw bytes.
pub fn pg_decode_bytea(raw: &str) -> Option<Vec<u8>> {
    let hex_str = raw.strip_prefix("\\x")?;
    if hex_str.len() % 2 != 0 {
        return None;
    }
    let bytes = hex_str.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut i = 0;
    while i < bytes.len() {
        let hi = hex_val(bytes[i])?;
        let lo = hex_val(bytes[i + 1])?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Some(out)
}

/// Thread-safe pooled PostgreSQL client (`r2d2` + `r2d2_postgres`).
#[derive(Clone)]
pub struct PgClient {
    config: PgConnConfig,
    pool: Pool<PostgresConnectionManager<NoTls>>,
}

impl fmt::Debug for PgClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (connections, idle_connections) = self.pool_status();
        f.debug_struct("PgClient")
            .field("host", &self.config.host)
            .field("port", &self.config.port)
            .field("user", &self.config.user)
            .field("database", &self.config.database)
            .field("connections", &connections)
            .field("idle_connections", &idle_connections)
            .finish()
    }
}

impl PgClient {
    pub fn from_url(url: &str) -> Result<Self, String> {
        let config = PgConnConfig::from_url(url)?;
        let manager = PostgresConnectionManager::new(config.to_postgres_config(), NoTls);
        let pool = Pool::builder()
            .max_size(DEFAULT_POOL_MAX_SIZE)
            .min_idle(Some(0))
            .connection_timeout(Duration::from_secs(DEFAULT_CONNECTION_TIMEOUT_SECS))
            .idle_timeout(Some(Duration::from_secs(DEFAULT_IDLE_TIMEOUT_SECS)))
            .build_unchecked(manager);
        Ok(Self { config, pool })
    }

    /// Returns `(connections, idle_connections)` from the underlying `r2d2` pool.
    pub fn pool_status(&self) -> (u32, u32) {
        let state = self.pool.state();
        (state.connections, state.idle_connections)
    }

    pub fn ping(&self) -> Result<(), String> {
        let _ = self.query("SELECT 1")?;
        Ok(())
    }

    pub fn execute(&self, sql: &str) -> Result<(), String> {
        let _ = self.query(sql)?;
        Ok(())
    }

    pub fn query(&self, sql: &str) -> Result<Vec<PgRow>, String> {
        let mut conn = self
            .pool
            .get()
            .map_err(|e| format!("pg pool get {}:{}: {}", self.config.host, self.config.port, e))?;
        let messages = conn.simple_query(sql).map_err(|e| {
            if let Some(db) = e.as_db_error() {
                format!(
                    "pg query error ({}): {}{}",
                    db.code().code(),
                    db.message(),
                    db.detail()
                        .map(|d| format!(" ({d})"))
                        .unwrap_or_default()
                )
            } else {
                format!("pg query error: {}", e)
            }
        })?;

        let mut rows = Vec::new();
        for msg in messages {
            if let SimpleQueryMessage::Row(row) = msg {
                let columns: Vec<String> = row
                    .columns()
                    .iter()
                    .map(|c| c.name().to_string())
                    .collect();
                let values: Vec<Option<String>> = (0..columns.len())
                    .map(|idx| row.get(idx).map(|v| v.to_string()))
                    .collect();
                rows.push(PgRow { columns, values });
            }
        }
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_postgres_urls_and_quotes_safely() {
        let cfg =
            PgConnConfig::from_url("postgresql+psycopg://agent:p%40ss@127.0.0.1:5432/agent_react")
                .unwrap();
        assert_eq!(cfg.user, "agent");
        assert_eq!(cfg.password, "p@ss");
        assert_eq!(cfg.host, "127.0.0.1");
        assert_eq!(cfg.port, 5432);
        assert_eq!(cfg.database, "agent_react");

        assert_eq!(pg_quote("a'b\0c"), "'a''bc'");
        assert_eq!(pg_opt_quote(None), "NULL");
        assert_eq!(pg_opt_quote(Some("")), "NULL");
        assert_eq!(pg_opt_quote(Some("ok")), "'ok'");

        let raw = b"hello\x00world";
        let encoded = pg_quote_bytea(raw);
        assert!(encoded.starts_with("'\\x"));
        assert_eq!(pg_decode_bytea("\\x68656c6c6f"), Some(b"hello".to_vec()));
    }

    #[test]
    fn client_debug_omits_password_and_exposes_pool_status() {
        let client =
            PgClient::from_url("postgres://agent:super_secret_pw@127.0.0.1:5432/agent_react")
                .unwrap();
        let dbg = format!("{:?}", client);
        assert!(dbg.contains("agent_react"));
        assert!(!dbg.contains("super_secret_pw"));
        let (connections, idle) = client.pool_status();
        assert_eq!(connections, 0);
        assert_eq!(idle, 0);
    }
}
