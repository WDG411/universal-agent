//! Async pooled PostgreSQL client backed by `deadpool-postgres` + `tokio-postgres`
//! with Extended Query (`$1/$2` parameter binding) and canonical [`PgRow`] decoding.

use std::error::Error as StdError;
use std::fmt;
use std::net::IpAddr;
use std::time::Duration;

use deadpool_postgres::{
    Config as DeadpoolPgConfig, ManagerConfig, Pool, PoolConfig, RecyclingMethod, Runtime, Timeouts,
};
use tokio_postgres::types::{FromSql, ToSql, Type};
use tokio_postgres::{NoTls, Row as PostgresRow};

use crate::crypto::hex_encode;

/// Parse a string user ID into PostgreSQL `bigint` (`i64`).
pub fn parse_pg_user_id(user_id: &str) -> Result<i64, String> {
    user_id
        .trim()
        .parse::<i64>()
        .map_err(|_| format!("invalid bigint user_id: {}", user_id))
}

const DEFAULT_POOL_MAX_SIZE: usize = 32;
const DEFAULT_CONNECTION_TIMEOUT_SECS: u64 = 5;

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

    fn to_deadpool_config(&self) -> DeadpoolPgConfig {
        let mut cfg = DeadpoolPgConfig::new();
        cfg.host = Some(self.host.clone());
        cfg.port = Some(self.port);
        cfg.user = Some(self.user.clone());
        if !self.password.is_empty() {
            cfg.password = Some(self.password.clone());
        }
        cfg.dbname = Some(self.database.clone());
        cfg.connect_timeout = Some(Duration::from_secs(DEFAULT_CONNECTION_TIMEOUT_SECS));
        cfg.manager = Some(ManagerConfig {
            recycling_method: RecyclingMethod::Fast,
        });
        cfg.pool = Some(PoolConfig {
            max_size: DEFAULT_POOL_MAX_SIZE,
            timeouts: Timeouts {
                wait: Some(Duration::from_secs(DEFAULT_CONNECTION_TIMEOUT_SECS)),
                create: Some(Duration::from_secs(DEFAULT_CONNECTION_TIMEOUT_SECS)),
                recycle: Some(Duration::from_secs(DEFAULT_CONNECTION_TIMEOUT_SECS)),
            },
            ..Default::default()
        });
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

/// Wrapper implementing `postgres::types::FromSql` for all common PostgreSQL wire types,
/// converting binary-encoded Extended Query column values into canonical [`PgRow`] strings.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PgTextCell(String);

impl<'a> FromSql<'a> for PgTextCell {
    fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn StdError + Sync + Send>> {
        decode_pg_binary_value(ty, raw)
            .map(Self)
            .map_err(|msg| Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, msg)) as _)
    }

    fn accepts(_ty: &Type) -> bool {
        true
    }
}

const PG_EPOCH_UNIX_SECS: i128 = 946_684_800; // 2000-01-01T00:00:00Z
const PG_EPOCH_UNIX_DAYS: i64 = 10_957;

fn civil_from_unix_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32)
}

fn format_pg_timestamp_micros(pg_micros: i64, with_tz: bool) -> String {
    let unix_micros = i128::from(pg_micros) + PG_EPOCH_UNIX_SECS * 1_000_000;
    let total_secs = unix_micros.div_euclid(1_000_000);
    let sub_micros = unix_micros.rem_euclid(1_000_000) as u32;
    let unix_days = total_secs.div_euclid(86_400) as i64;
    let secs_of_day = total_secs.rem_euclid(86_400) as u32;
    let (year, month, day) = civil_from_unix_days(unix_days);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;
    let tz = if with_tz { "Z" } else { "" };
    if sub_micros == 0 {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}",
            year, month, day, hour, minute, second, tz
        )
    } else {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:06}{}",
            year, month, day, hour, minute, second, sub_micros, tz
        )
    }
}

fn format_pg_date_days(pg_days: i32) -> String {
    let (year, month, day) = civil_from_unix_days(i64::from(pg_days) + PG_EPOCH_UNIX_DAYS);
    format!("{:04}-{:02}-{:02}", year, month, day)
}

fn format_pg_uuid(raw: &[u8]) -> Result<String, String> {
    if raw.len() != 16 {
        return Err(format!("invalid uuid binary length: {}", raw.len()));
    }
    Ok(format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        raw[0], raw[1], raw[2], raw[3],
        raw[4], raw[5],
        raw[6], raw[7],
        raw[8], raw[9],
        raw[10], raw[11], raw[12], raw[13], raw[14], raw[15],
    ))
}

/// Decode a PostgreSQL Extended Query binary column value into a [`PgRow`] string.
pub(crate) fn decode_pg_binary_value(ty: &Type, raw: &[u8]) -> Result<String, String> {
    match *ty {
        Type::BOOL => {
            let v = bool::from_sql(ty, raw).map_err(|e| format!("decode bool failed: {}", e))?;
            Ok(if v { "t".to_string() } else { "f".to_string() })
        }
        Type::INT2 => i16::from_sql(ty, raw)
            .map(|v| v.to_string())
            .map_err(|e| format!("decode int2 failed: {}", e)),
        Type::INT4 => i32::from_sql(ty, raw)
            .map(|v| v.to_string())
            .map_err(|e| format!("decode int4 failed: {}", e)),
        Type::INT8 => i64::from_sql(ty, raw)
            .map(|v| v.to_string())
            .map_err(|e| format!("decode int8 failed: {}", e)),
        Type::OID => u32::from_sql(ty, raw)
            .map(|v| v.to_string())
            .map_err(|e| format!("decode oid failed: {}", e)),
        Type::FLOAT4 => f32::from_sql(ty, raw)
            .map(|v| v.to_string())
            .map_err(|e| format!("decode float4 failed: {}", e)),
        Type::FLOAT8 => f64::from_sql(ty, raw)
            .map(|v| v.to_string())
            .map_err(|e| format!("decode float8 failed: {}", e)),
        Type::TEXT | Type::VARCHAR | Type::BPCHAR | Type::NAME | Type::UNKNOWN | Type::JSON => {
            Ok(String::from_utf8_lossy(raw).into_owned())
        }
        Type::JSONB => {
            // PostgreSQL binary JSONB prepends a 1-byte version tag (0x01) before UTF-8 JSON.
            let body = if raw.first() == Some(&1) {
                &raw[1..]
            } else {
                raw
            };
            Ok(String::from_utf8_lossy(body).into_owned())
        }
        Type::UUID => format_pg_uuid(raw),
        Type::BYTEA => Ok(format!("\\x{}", hex_encode(raw))),
        Type::TIMESTAMPTZ => {
            let bytes: [u8; 8] = raw
                .try_into()
                .map_err(|_| format!("invalid timestamptz binary length: {}", raw.len()))?;
            Ok(format_pg_timestamp_micros(i64::from_be_bytes(bytes), true))
        }
        Type::TIMESTAMP => {
            let bytes: [u8; 8] = raw
                .try_into()
                .map_err(|_| format!("invalid timestamp binary length: {}", raw.len()))?;
            Ok(format_pg_timestamp_micros(i64::from_be_bytes(bytes), false))
        }
        Type::DATE => {
            let bytes: [u8; 4] = raw
                .try_into()
                .map_err(|_| format!("invalid date binary length: {}", raw.len()))?;
            Ok(format_pg_date_days(i32::from_be_bytes(bytes)))
        }
        Type::INET => IpAddr::from_sql(ty, raw)
            .map(|ip| ip.to_string())
            .map_err(|e| format!("decode inet failed: {}", e)),
        _ => match std::str::from_utf8(raw) {
            Ok(s) => Ok(s.to_string()),
            Err(_) => Ok(format!("\\x{}", hex_encode(raw))),
        },
    }
}

fn format_pg_error(e: &tokio_postgres::Error) -> String {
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
}

fn postgres_row_to_pg_row(row: &PostgresRow) -> Result<PgRow, String> {
    let cols = row.columns();
    let mut columns = Vec::with_capacity(cols.len());
    let mut values = Vec::with_capacity(cols.len());
    for (idx, col) in cols.iter().enumerate() {
        columns.push(col.name().to_string());
        let cell: Option<PgTextCell> = row.try_get(idx).map_err(|e| {
            format!(
                "pg decode column '{}' ({}) failed: {}",
                col.name(),
                col.type_().name(),
                e
            )
        })?;
        values.push(cell.map(|c| c.0));
    }
    Ok(PgRow { columns, values })
}

/// Thread-safe async pooled PostgreSQL client (`deadpool-postgres` + `tokio-postgres`).
#[derive(Clone)]
pub struct PgClient {
    config: PgConnConfig,
    pool: Pool,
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
        let pool = config
            .to_deadpool_config()
            .create_pool(Some(Runtime::Tokio1), NoTls)
            .map_err(|e| format!("pg create pool {}:{}: {}", config.host, config.port, e))?;
        Ok(Self { config, pool })
    }

    /// Returns `(connections, idle_connections)` from the underlying `deadpool-postgres` pool.
    pub fn pool_status(&self) -> (u32, u32) {
        let state = self.pool.status();
        (state.size as u32, state.available.max(0) as u32)
    }

    pub async fn ping(&self) -> Result<(), String> {
        let _ = self.query_params("SELECT 1", &[]).await?;
        Ok(())
    }

/// Rewrites `$N::uuid`, `$N::jsonb`, and `$N::timestamptz` into `$N::text::...` so PostgreSQL
/// Extended Query infers parameter `$N` as `TEXT` (matching Rust `&str`/`&String`/`Option<&str>`),
/// then casts server-side to the target type without altering `$N::text[]::uuid[]` or string literals.
fn normalize_text_casts(sql: &str) -> std::borrow::Cow<'_, str> {
    if !sql.contains("::uuid") && !sql.contains("::jsonb") && !sql.contains("::timestamptz") {
        return std::borrow::Cow::Borrowed(sql);
    }
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len() + 32);
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            let start = i;
            i += 1;
            let digits_start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i > digits_start && sql[i..].starts_with("::") {
                let rest = &sql[i + 2..];
                let matched_cast = ["timestamptz", "jsonb", "uuid"].into_iter().find(|cast| {
                    if let Some(after) = rest.strip_prefix(cast) {
                        !after
                            .bytes()
                            .next()
                            .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'[')
                    } else {
                        false
                    }
                });
                if let Some(cast) = matched_cast {
                    out.push_str(&sql[start..i]);
                    out.push_str("::text::");
                    out.push_str(cast);
                    i += 2 + cast.len();
                    continue;
                }
            }
            out.push_str(&sql[start..i]);
        } else {
            let ch = sql[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    std::borrow::Cow::Owned(out)
}

    /// Execute a parameterized PostgreSQL Extended Query (`$1`, `$2`, ...) using
    /// protocol-level parameter binding and return rows converted into [`PgRow`].
    pub async fn query_params(
        &self,
        sql: &str,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Vec<PgRow>, String> {
        let conn = self.pool.get().await.map_err(|e| {
            format!(
                "pg pool get {}:{}: {}",
                self.config.host, self.config.port, e
            )
        })?;
        let effective_sql = Self::normalize_text_casts(sql);
        let pg_rows = conn
            .query(effective_sql.as_ref(), params)
            .await
            .map_err(|e| format_pg_error(&e))?;
        let mut rows = Vec::with_capacity(pg_rows.len());
        for row in pg_rows {
            rows.push(postgres_row_to_pg_row(&row)?);
        }
        Ok(rows)
    }

    /// Execute a parameterized PostgreSQL Extended Query DML/DDL statement (`$1`, `$2`, ...)
    /// and return the number of affected rows.
    pub async fn execute_params(
        &self,
        sql: &str,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<u64, String> {
        let conn = self.pool.get().await.map_err(|e| {
            format!(
                "pg pool get {}:{}: {}",
                self.config.host, self.config.port, e
            )
        })?;
        let effective_sql = Self::normalize_text_casts(sql);
        conn.execute(effective_sql.as_ref(), params)
            .await
            .map_err(|e| format_pg_error(&e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_postgres_urls_and_decodes_bytea() {
        let cfg =
            PgConnConfig::from_url("postgresql+psycopg://agent:p%40ss@127.0.0.1:5432/agent_react")
                .unwrap();
        assert_eq!(cfg.user, "agent");
        assert_eq!(cfg.password, "p@ss");
        assert_eq!(cfg.host, "127.0.0.1");
        assert_eq!(cfg.port, 5432);
        assert_eq!(cfg.database, "agent_react");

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

    #[test]
    fn decodes_extended_query_binary_types_into_pg_row_strings() {
        assert_eq!(decode_pg_binary_value(&Type::BOOL, &[1]).unwrap(), "t");
        assert_eq!(decode_pg_binary_value(&Type::BOOL, &[0]).unwrap(), "f");
        assert_eq!(
            decode_pg_binary_value(&Type::INT2, &42_i16.to_be_bytes()).unwrap(),
            "42"
        );
        assert_eq!(
            decode_pg_binary_value(&Type::INT4, &(-12345_i32).to_be_bytes()).unwrap(),
            "-12345"
        );
        assert_eq!(
            decode_pg_binary_value(&Type::INT8, &9_876_543_210_i64.to_be_bytes()).unwrap(),
            "9876543210"
        );
        assert_eq!(
            decode_pg_binary_value(&Type::FLOAT4, &1.5_f32.to_be_bytes()).unwrap(),
            "1.5"
        );
        assert_eq!(
            decode_pg_binary_value(&Type::FLOAT8, &3.25_f64.to_be_bytes()).unwrap(),
            "3.25"
        );
        assert_eq!(
            decode_pg_binary_value(&Type::TEXT, b"hello world").unwrap(),
            "hello world"
        );
        assert_eq!(
            decode_pg_binary_value(&Type::VARCHAR, b"varchar-val").unwrap(),
            "varchar-val"
        );

        let uuid_bytes: [u8; 16] = [
            0x55, 0x0e, 0x84, 0x00, 0xe2, 0x9b, 0x41, 0xd4, 0xa7, 0x16, 0x44, 0x66, 0x55, 0x44,
            0x00, 0x00,
        ];
        assert_eq!(
            decode_pg_binary_value(&Type::UUID, &uuid_bytes).unwrap(),
            "550e8400-e29b-41d4-a716-446655440000"
        );
        assert!(decode_pg_binary_value(&Type::UUID, &[1, 2, 3]).is_err());

        // JSON and JSONB (with 0x01 version prefix)
        assert_eq!(
            decode_pg_binary_value(&Type::JSON, br#"{"a":1}"#).unwrap(),
            r#"{"a":1}"#
        );
        let mut jsonb_raw = vec![0x01];
        jsonb_raw.extend_from_slice(br#"{"k":"v"}"#);
        assert_eq!(
            decode_pg_binary_value(&Type::JSONB, &jsonb_raw).unwrap(),
            r#"{"k":"v"}"#
        );

        // BYTEA matches SimpleQuery `\x...` format and round-trips through pg_decode_bytea
        let bytea_str = decode_pg_binary_value(&Type::BYTEA, b"\xde\xad\xbe\xef").unwrap();
        assert_eq!(bytea_str, "\\xdeadbeef");
        assert_eq!(pg_decode_bytea(&bytea_str), Some(vec![0xde, 0xad, 0xbe, 0xef]));

        // TIMESTAMPTZ / TIMESTAMP / DATE (PG epoch 2000-01-01T00:00:00Z)
        assert_eq!(
            decode_pg_binary_value(&Type::TIMESTAMPTZ, &0_i64.to_be_bytes()).unwrap(),
            "2000-01-01T00:00:00Z"
        );
        assert_eq!(
            decode_pg_binary_value(&Type::TIMESTAMP, &1_500_000_i64.to_be_bytes()).unwrap(),
            "2000-01-01T00:00:01.500000"
        );
        assert_eq!(
            decode_pg_binary_value(&Type::DATE, &0_i32.to_be_bytes()).unwrap(),
            "2000-01-01"
        );

        // PgTextCell accepts arbitrary PostgreSQL types and parses via FromSql
        assert!(PgTextCell::accepts(&Type::JSONB));
        assert!(PgTextCell::accepts(&Type::UUID));
        let cell = PgTextCell::from_sql(&Type::INT4, &77_i32.to_be_bytes()).unwrap();
        assert_eq!(cell.0, "77");
    }
}
