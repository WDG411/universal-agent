//! Pure-Rust PostgreSQL Wire Protocol v3 client over `std::net::TcpStream`.
//! Supports Cleartext, MD5, and SCRAM-SHA-256 authentication (PostgreSQL 16 default),
//! SimpleQuery execution, and safe SQL literal / bytea encoding helpers.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use crate::crypto::{
    base64_flexible_decode, base64_std_encode, hex_encode, hmac_sha256, sha256, unix_now_secs,
};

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

/// Thread-safe PostgreSQL client factory (opens short-lived TCP connections with timeouts).
#[derive(Debug, Clone)]
pub struct PgClient {
    config: PgConnConfig,
}

impl PgClient {
    pub fn from_url(url: &str) -> Result<Self, String> {
        Ok(Self {
            config: PgConnConfig::from_url(url)?,
        })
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
        let addr = format!("{}:{}", self.config.host, self.config.port);
        let mut stream =
            TcpStream::connect(&addr).map_err(|e| format!("pg connect {} failed: {}", addr, e))?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

        self.handshake(&mut stream)?;
        let rows = run_simple_query(&mut stream, sql)?;
        let _ = write_terminate(&mut stream);
        Ok(rows)
    }

    fn handshake(&self, stream: &mut TcpStream) -> Result<(), String> {
        let mut params = Vec::new();
        params.extend_from_slice(&196608u32.to_be_bytes()); // Protocol 3.0
        for (k, v) in [
            ("user", self.config.user.as_str()),
            ("database", self.config.database.as_str()),
            ("client_encoding", "UTF8"),
        ] {
            params.extend_from_slice(k.as_bytes());
            params.push(0);
            params.extend_from_slice(v.as_bytes());
            params.push(0);
        }
        params.push(0);

        let total_len = (4 + params.len()) as u32;
        stream
            .write_all(&total_len.to_be_bytes())
            .map_err(|e| format!("pg write startup len: {}", e))?;
        stream
            .write_all(&params)
            .map_err(|e| format!("pg write startup: {}", e))?;
        stream.flush().map_err(|e| format!("pg flush: {}", e))?;

        let mut scram_state: Option<ScramState> = None;

        loop {
            let (tag, payload) = read_msg(stream)?;
            match tag {
                b'R' => {
                    if payload.len() < 4 {
                        return Err("pg malformed auth message".to_string());
                    }
                    let auth_code = u32::from_be_bytes([
                        payload[0], payload[1], payload[2], payload[3],
                    ]);
                    match auth_code {
                        0 => {} // AuthenticationOk
                        3 => {
                            // Cleartext password
                            let mut body = self.config.password.as_bytes().to_vec();
                            body.push(0);
                            write_msg(stream, b'p', &body)?;
                        }
                        5 => {
                            // MD5 password (salt = 4 bytes)
                            if payload.len() < 8 {
                                return Err("pg md5 salt missing".to_string());
                            }
                            let salt = &payload[4..8];
                            let inner = md5_hex(
                                &[self.config.password.as_bytes(), self.config.user.as_bytes()]
                                    .concat(),
                            );
                            let outer = md5_hex(&[inner.as_bytes(), salt].concat());
                            let mut body = format!("md5{}\0", outer).into_bytes();
                            write_msg(stream, b'p', &body)?;
                            body.clear();
                        }
                        10 => {
                            // AuthenticationSASL
                            let mechs = String::from_utf8_lossy(&payload[4..]);
                            if !mechs.contains("SCRAM-SHA-256") {
                                return Err(format!("pg unsupported SASL mechanisms: {}", mechs));
                            }
                            let nonce = format!("r{:x}{:x}", unix_now_secs(), 0x5a7f1923u32);
                            let client_first_bare =
                                format!("n={},r={}", scram_escape(&self.config.user), nonce);
                            let client_first_msg = format!("n,,{}", client_first_bare);
                            let mut body = Vec::new();
                            body.extend_from_slice(b"SCRAM-SHA-256\0");
                            body.extend_from_slice(&(client_first_msg.len() as i32).to_be_bytes());
                            body.extend_from_slice(client_first_msg.as_bytes());
                            write_msg(stream, b'p', &body)?;
                            scram_state = Some(ScramState {
                                client_nonce: nonce,
                                client_first_bare,
                            });
                        }
                        11 => {
                            // AuthenticationSASLContinue
                            let st = scram_state
                                .as_ref()
                                .ok_or_else(|| "pg unexpected SASLContinue".to_string())?;
                            let server_first = String::from_utf8_lossy(&payload[4..]).to_string();
                            let client_final =
                                build_scram_client_final(&self.config.password, st, &server_first)?;
                            write_msg(stream, b'p', client_final.as_bytes())?;
                        }
                        12 => {
                            // AuthenticationSASLFinal
                        }
                        other => {
                            return Err(format!("pg unsupported auth method: {}", other));
                        }
                    }
                }
                b'S' | b'K' | b'N' => {} // ParameterStatus, BackendKeyData, Notice
                b'Z' => return Ok(()),    // ReadyForQuery
                b'E' => return Err(format!("pg auth error: {}", parse_pg_error(&payload))),
                _ => {}
            }
        }
    }
}

struct ScramState {
    client_nonce: String,
    client_first_bare: String,
}

fn scram_escape(s: &str) -> String {
    s.replace('=', "=3D").replace(',', "=2C")
}

fn pbkdf2_hmac_sha256(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut salt_block = Vec::with_capacity(salt.len() + 4);
    salt_block.extend_from_slice(salt);
    salt_block.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac_sha256(password, &salt_block);
    let mut out = u;
    for _ in 1..iterations {
        u = hmac_sha256(password, &u);
        for i in 0..32 {
            out[i] ^= u[i];
        }
    }
    out
}

fn build_scram_client_final(
    password: &str,
    st: &ScramState,
    server_first: &str,
) -> Result<String, String> {
    let mut r_val = None;
    let mut s_val = None;
    let mut i_val = None;
    for part in server_first.split(',') {
        if let Some(v) = part.strip_prefix("r=") {
            r_val = Some(v);
        } else if let Some(v) = part.strip_prefix("s=") {
            s_val = Some(v);
        } else if let Some(v) = part.strip_prefix("i=") {
            i_val = v.parse::<u32>().ok();
        }
    }
    let server_nonce = r_val.ok_or_else(|| "scram missing r=".to_string())?;
    if !server_nonce.starts_with(&st.client_nonce) {
        return Err("scram server nonce mismatch".to_string());
    }
    let salt_b64 = s_val.ok_or_else(|| "scram missing s=".to_string())?;
    let salt = base64_flexible_decode(salt_b64).map_err(|_| "scram bad salt".to_string())?;
    let iterations = i_val.ok_or_else(|| "scram missing i=".to_string())?;

    let salted_password = pbkdf2_hmac_sha256(password.as_bytes(), &salt, iterations);
    let client_key = hmac_sha256(&salted_password, b"Client Key");
    let stored_key = sha256(&client_key);

    let client_final_without_proof = format!("c=biws,r={}", server_nonce);
    let auth_message = format!(
        "{},{},{}",
        st.client_first_bare, server_first, client_final_without_proof
    );
    let client_sig = hmac_sha256(&stored_key, auth_message.as_bytes());
    let mut proof = [0u8; 32];
    for idx in 0..32 {
        proof[idx] = client_key[idx] ^ client_sig[idx];
    }
    Ok(format!(
        "{},p={}",
        client_final_without_proof,
        base64_std_encode(&proof)
    ))
}

fn run_simple_query(stream: &mut TcpStream, sql: &str) -> Result<Vec<PgRow>, String> {
    let mut body = sql.as_bytes().to_vec();
    body.push(0);
    write_msg(stream, b'Q', &body)?;

    let mut columns: Vec<String> = Vec::new();
    let mut rows: Vec<PgRow> = Vec::new();
    let mut error: Option<String> = None;

    loop {
        let (tag, payload) = read_msg(stream)?;
        match tag {
            b'T' => {
                // RowDescription
                columns = parse_row_description(&payload);
            }
            b'D' => {
                // DataRow
                let values = parse_data_row(&payload);
                rows.push(PgRow {
                    columns: columns.clone(),
                    values,
                });
            }
            b'E' => {
                error = Some(parse_pg_error(&payload));
            }
            b'Z' => break, // ReadyForQuery
            _ => {}
        }
    }

    if let Some(err) = error {
        Err(err)
    } else {
        Ok(rows)
    }
}

fn parse_row_description(payload: &[u8]) -> Vec<String> {
    if payload.len() < 2 {
        return Vec::new();
    }
    let count = u16::from_be_bytes([payload[0], payload[1]]) as usize;
    let mut cols = Vec::with_capacity(count);
    let mut idx = 2;
    for _ in 0..count {
        let start = idx;
        while idx < payload.len() && payload[idx] != 0 {
            idx += 1;
        }
        let name = String::from_utf8_lossy(&payload[start..idx]).into_owned();
        cols.push(name);
        idx += 1 + 18; // NUL + 18 bytes of field metadata
        if idx > payload.len() {
            break;
        }
    }
    cols
}

fn parse_data_row(payload: &[u8]) -> Vec<Option<String>> {
    if payload.len() < 2 {
        return Vec::new();
    }
    let count = u16::from_be_bytes([payload[0], payload[1]]) as usize;
    let mut vals = Vec::with_capacity(count);
    let mut idx = 2;
    for _ in 0..count {
        if idx + 4 > payload.len() {
            break;
        }
        let len = i32::from_be_bytes([
            payload[idx],
            payload[idx + 1],
            payload[idx + 2],
            payload[idx + 3],
        ]);
        idx += 4;
        if len < 0 {
            vals.push(None);
        } else {
            let end = (idx + len as usize).min(payload.len());
            let s = String::from_utf8_lossy(&payload[idx..end]).into_owned();
            vals.push(Some(s));
            idx = end;
        }
    }
    vals
}

fn parse_pg_error(payload: &[u8]) -> String {
    let mut idx = 0;
    let mut msg = String::new();
    let mut detail = String::new();
    while idx < payload.len() {
        let code = payload[idx];
        idx += 1;
        if code == 0 {
            break;
        }
        let start = idx;
        while idx < payload.len() && payload[idx] != 0 {
            idx += 1;
        }
        let val = String::from_utf8_lossy(&payload[start..idx]);
        if code == b'M' {
            msg = val.into_owned();
        } else if code == b'D' {
            detail = val.into_owned();
        }
        idx += 1;
    }
    if detail.is_empty() {
        msg
    } else {
        format!("{} ({})", msg, detail)
    }
}

fn write_msg(stream: &mut TcpStream, tag: u8, payload: &[u8]) -> Result<(), String> {
    let len = (4 + payload.len()) as u32;
    stream
        .write_all(&[tag])
        .map_err(|e| format!("pg write tag: {}", e))?;
    stream
        .write_all(&len.to_be_bytes())
        .map_err(|e| format!("pg write len: {}", e))?;
    stream
        .write_all(payload)
        .map_err(|e| format!("pg write payload: {}", e))?;
    stream.flush().map_err(|e| format!("pg flush: {}", e))
}

fn write_terminate(stream: &mut TcpStream) -> Result<(), String> {
    write_msg(stream, b'X', &[])
}

fn read_msg(stream: &mut TcpStream) -> Result<(u8, Vec<u8>), String> {
    let mut hdr = [0u8; 5];
    stream
        .read_exact(&mut hdr)
        .map_err(|e| format!("pg read header: {}", e))?;
    let tag = hdr[0];
    let len = u32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
    if len < 4 || len > 32 * 1024 * 1024 {
        return Err(format!("pg invalid message length: {}", len));
    }
    let mut payload = vec![0u8; len - 4];
    if !payload.is_empty() {
        stream
            .read_exact(&mut payload)
            .map_err(|e| format!("pg read payload: {}", e))?;
    }
    Ok((tag, payload))
}

// Minimal RFC 1321 MD5 for legacy PG MD5 authentication.
fn md5_hex(data: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let mut a0: u32 = 0x67452301;
    let mut b0: u32 = 0xefcdab89;
    let mut c0: u32 = 0x98badcfe;
    let mut d0: u32 = 0x10325476;

    for chunk in msg.chunks_exact(64) {
        let mut m = [0u32; 16];
        for (i, w) in m.iter_mut().enumerate() {
            *w = u32::from_le_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let tmp = d;
            d = c;
            c = b;
            b = b.wrapping_add(
                a.wrapping_add(f)
                    .wrapping_add(K[i])
                    .wrapping_add(m[g])
                    .rotate_left(S[i]),
            );
            a = tmp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut digest = [0u8; 16];
    digest[0..4].copy_from_slice(&a0.to_le_bytes());
    digest[4..8].copy_from_slice(&b0.to_le_bytes());
    digest[8..12].copy_from_slice(&c0.to_le_bytes());
    digest[12..16].copy_from_slice(&d0.to_le_bytes());
    hex_encode(&digest)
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
        let raw = b"hello\x00world";
        let encoded = pg_quote_bytea(raw);
        assert!(encoded.starts_with("'\\x"));
        assert_eq!(pg_decode_bytea("\\x68656c6c6f"), Some(b"hello".to_vec()));
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
    }
}
