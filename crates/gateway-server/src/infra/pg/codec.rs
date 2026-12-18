//! PostgreSQL wire-level row representation and Extended Query binary decoding.

use std::error::Error as StdError;
use std::net::IpAddr;

use tokio_postgres::types::{FromSql, Type};

use crate::crypto::hex_encode;

pub(crate) fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// A single row returned by a PostgreSQL query, normalized to optional string cells.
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
pub(crate) struct PgTextCell(pub(crate) String);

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
