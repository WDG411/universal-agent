//! Async pooled PostgreSQL client backed by `deadpool-postgres` + `tokio-postgres`
//! with Extended Query (`$1/$2` parameter binding) and canonical [`PgRow`] decoding.

mod codec;

use std::fmt;
use std::time::Duration;

use deadpool_postgres::{
    Config as DeadpoolPgConfig, ManagerConfig, Object as DeadpoolPgObject, Pool, PoolConfig,
    RecyclingMethod, Runtime, Timeouts, Transaction as DeadpoolPgTransaction,
};
use tokio_postgres::types::ToSql;
#[cfg(test)]
use tokio_postgres::types::{FromSql, Type};
use tokio_postgres::{NoTls, Row as PostgresRow};

#[cfg(test)]
use codec::decode_pg_binary_value;
use codec::{hex_val, PgTextCell};
pub use codec::{pg_decode_bytea, PgRow};

/// Parse a string user ID into PostgreSQL `bigint` (`i64`).
pub fn parse_pg_user_id(user_id: &str) -> Result<i64, String> {
    user_id
        .trim()
        .parse::<i64>()
        .map_err(|_| format!("invalid bigint user_id: {}", user_id))
}

/// Escape special characters (`\`, `%`, `_`) for PostgreSQL `LIKE`/`ILIKE` patterns
/// using the default backslash escape character.
pub fn escape_pg_like(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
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

    /// Open a dedicated non-pooled `tokio-postgres` connection subscribed to `LISTEN <channel>`.
    /// Returns the live client (drop to close) and an unbounded receiver of notification payloads.
    pub async fn connect_listen_channel(
        &self,
        channel: &str,
    ) -> Result<(tokio_postgres::Client, tokio::sync::mpsc::UnboundedReceiver<String>), String> {
        if channel.is_empty()
            || !channel
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(format!("invalid postgres LISTEN channel name: {channel}"));
        }
        let mut pg_cfg = tokio_postgres::Config::new();
        pg_cfg
            .host(&self.config.host)
            .port(self.config.port)
            .user(&self.config.user)
            .dbname(&self.config.database)
            .connect_timeout(Duration::from_secs(DEFAULT_CONNECTION_TIMEOUT_SECS));
        if !self.config.password.is_empty() {
            pg_cfg.password(&self.config.password);
        }
        let (client, mut connection) = pg_cfg
            .connect(NoTls)
            .await
            .map_err(|e| format!("pg LISTEN connect {}:{}: {}", self.config.host, self.config.port, e))?;

        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut stream = futures_util::stream::poll_fn(move |cx| connection.poll_message(cx));
            use futures_util::StreamExt;
            while let Some(item) = stream.next().await {
                match item {
                    Ok(tokio_postgres::AsyncMessage::Notification(notif)) => {
                        if tx.send(notif.payload().to_string()).is_err() {
                            break;
                        }
                    }
                    Ok(_) => {}
                    Err(err) => {
                        eprintln!("[pg_listen] connection error: {err}");
                        break;
                    }
                }
            }
        });

        client
            .batch_execute(&format!("LISTEN {channel}"))
            .await
            .map_err(|e| format!("pg LISTEN {channel} failed: {e}"))?;
        Ok((client, rx))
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
    let mut in_single_quote = false;
    while i < bytes.len() {
        if in_single_quote {
            if bytes[i] == b'\'' {
                out.push('\'');
                i += 1;
                if i < bytes.len() && bytes[i] == b'\'' {
                    out.push('\'');
                    i += 1;
                } else {
                    in_single_quote = false;
                }
            } else {
                let Some(ch) = sql[i..].chars().next() else {
                    break;
                };
                out.push(ch);
                i += ch.len_utf8();
            }
            continue;
        }
        if bytes[i] == b'\'' {
            in_single_quote = true;
            out.push('\'');
            i += 1;
            continue;
        }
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
            let Some(ch) = sql[i..].chars().next() else {
                break;
            };
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    std::borrow::Cow::Owned(out)
}

    /// Acquire a pooled PostgreSQL connection for starting an explicit transaction.
    pub async fn acquire(&self) -> Result<PgConn, String> {
        let conn = self.pool.get().await.map_err(|e| {
            format!(
                "pg pool get {}:{}: {}",
                self.config.host, self.config.port, e
            )
        })?;
        Ok(PgConn { conn })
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
        let stmt = conn
            .prepare_cached(effective_sql.as_ref())
            .await
            .map_err(|e| format_pg_error(&e))?;
        let pg_rows = conn
            .query(&stmt, params)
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
        let stmt = conn
            .prepare_cached(effective_sql.as_ref())
            .await
            .map_err(|e| format_pg_error(&e))?;
        conn.execute(&stmt, params)
            .await
            .map_err(|e| format_pg_error(&e))
    }
}

/// Pooled PostgreSQL connection handle used to start explicit transactions.
pub struct PgConn {
    conn: DeadpoolPgObject,
}

impl PgConn {
    /// Start a PostgreSQL transaction. Dropping [`PgTx`] without calling [`PgTx::commit`]
    /// automatically rolls back the transaction.
    pub async fn begin(&mut self) -> Result<PgTx<'_>, String> {
        let tx = self
            .conn
            .transaction()
            .await
            .map_err(|e| format_pg_error(&e))?;
        Ok(PgTx { tx })
    }
}

/// Active PostgreSQL transaction supporting parameterized queries and automatic rollback on drop.
pub struct PgTx<'a> {
    tx: DeadpoolPgTransaction<'a>,
}

impl<'a> PgTx<'a> {
    pub async fn query_params(
        &self,
        sql: &str,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<Vec<PgRow>, String> {
        let effective_sql = PgClient::normalize_text_casts(sql);
        let stmt = self
            .tx
            .prepare_cached(effective_sql.as_ref())
            .await
            .map_err(|e| format_pg_error(&e))?;
        let pg_rows = self
            .tx
            .query(&stmt, params)
            .await
            .map_err(|e| format_pg_error(&e))?;
        let mut rows = Vec::with_capacity(pg_rows.len());
        for row in pg_rows {
            rows.push(postgres_row_to_pg_row(&row)?);
        }
        Ok(rows)
    }

    pub async fn execute_params(
        &self,
        sql: &str,
        params: &[&(dyn ToSql + Sync)],
    ) -> Result<u64, String> {
        let effective_sql = PgClient::normalize_text_casts(sql);
        let stmt = self
            .tx
            .prepare_cached(effective_sql.as_ref())
            .await
            .map_err(|e| format_pg_error(&e))?;
        self.tx
            .execute(&stmt, params)
            .await
            .map_err(|e| format_pg_error(&e))
    }

    pub async fn commit(self) -> Result<(), String> {
        self.tx.commit().await.map_err(|e| format_pg_error(&e))
    }
}


#[cfg(test)]
mod tests;
