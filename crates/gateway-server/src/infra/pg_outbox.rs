//! PostgreSQL-backed transactional outbox and idempotent consumer ledger
//! (`infra.outbox_events` and `infra.consumed_events`).

use crate::pg::{pg_quote, PgClient};

#[derive(Debug, Clone)]
pub struct PgOutboxRow {
    pub id: String,
    pub event_key: String,
    pub routing_key: String,
    pub payload_json: String,
    pub attempts: i32,
}

#[derive(Debug, Clone)]
pub struct PgOutboxStore {
    pg: PgClient,
}

impl PgOutboxStore {
    pub fn new(pg: PgClient) -> Self {
        Self { pg }
    }

    /// Enqueues an event idempotently (`ON CONFLICT (event_key) DO NOTHING`).
    pub fn enqueue_event(
        &self,
        event_key: &str,
        routing_key: &str,
        payload_json: &str,
    ) -> Result<(), String> {
        let sql = format!(
            "INSERT INTO infra.outbox_events (event_key, routing_key, payload) \
             VALUES ({}, {}, {}::jsonb) \
             ON CONFLICT (event_key) DO NOTHING",
            pg_quote(event_key),
            pg_quote(routing_key),
            pg_quote(payload_json),
        );
        self.pg.execute(&sql)
    }

    /// Atomically claims up to `batch_size` due or lease-expired outbox rows
    /// using `FOR UPDATE SKIP LOCKED`.
    pub fn claim_batch(
        &self,
        batch_size: usize,
        lease_secs: i64,
    ) -> Result<Vec<PgOutboxRow>, String> {
        if batch_size == 0 {
            return Ok(Vec::new());
        }
        let lease_secs = lease_secs.max(1);
        let sql = format!(
            "WITH claimed AS ( \
                SELECT id \
                FROM infra.outbox_events \
                WHERE (status = 'pending' AND available_at <= NOW()) \
                   OR (status = 'processing' AND (locked_until IS NULL OR locked_until <= NOW())) \
                ORDER BY available_at ASC, created_at ASC \
                LIMIT {} \
                FOR UPDATE SKIP LOCKED \
             ) \
             UPDATE infra.outbox_events o \
             SET status = 'processing', \
                 locked_until = NOW() + make_interval(secs => {}) \
             FROM claimed \
             WHERE o.id = claimed.id \
             RETURNING o.id::text AS id, o.event_key, o.routing_key, \
                       o.payload::text AS payload_json, o.attempts",
            batch_size, lease_secs,
        );
        let rows = self.pg.query(&sql)?;
        Ok(rows
            .into_iter()
            .map(|row| PgOutboxRow {
                id: row.get_str("id"),
                event_key: row.get_str("event_key"),
                routing_key: row.get_str("routing_key"),
                payload_json: row.get_str("payload_json"),
                attempts: row.get_i64("attempts").unwrap_or(0) as i32,
            })
            .collect())
    }

    /// Marks the given outbox row IDs as published.
    pub fn mark_published(&self, ids: &[String]) -> Result<(), String> {
        if ids.is_empty() {
            return Ok(());
        }
        let id_list = format_uuid_list(ids);
        let sql = format!(
            "UPDATE infra.outbox_events \
             SET status = 'published', \
                 published_at = NOW(), \
                 locked_until = NULL, \
                 last_error = NULL \
             WHERE id IN ({})",
            id_list,
        );
        self.pg.execute(&sql)
    }

    /// Increments `attempts`, applies exponential backoff (capped at 300s), and
    /// transitions to `'failed'` once `attempts + 1 >= max_attempts` (otherwise `'pending'`).
    pub fn mark_retry_or_failed(
        &self,
        id: &str,
        max_attempts: i32,
        error: &str,
    ) -> Result<(), String> {
        let max_attempts = max_attempts.max(1);
        let sql = format!(
            "UPDATE infra.outbox_events \
             SET attempts = attempts + 1, \
                 last_error = {}, \
                 locked_until = NULL, \
                 status = CASE WHEN attempts + 1 >= {} THEN 'failed' ELSE 'pending' END, \
                 available_at = NOW() + make_interval(secs => LEAST(300, POWER(2, LEAST(attempts, 10))::int * 5)) \
             WHERE id = {}::uuid",
            pg_quote(error),
            max_attempts,
            pg_quote(id),
        );
        self.pg.execute(&sql)
    }

    /// Releases active processing leases back to `'pending'`.
    pub fn release_leases(&self, ids: &[String]) -> Result<(), String> {
        if ids.is_empty() {
            return Ok(());
        }
        let id_list = format_uuid_list(ids);
        let sql = format!(
            "UPDATE infra.outbox_events \
             SET status = 'pending', \
                 locked_until = NULL \
             WHERE id IN ({}) \
               AND status = 'processing'",
            id_list,
        );
        self.pg.execute(&sql)
    }

    /// Atomically acquires (or reclaims an expired) consumer processing lease.
    /// Returns `true` if this caller owns the lease, or `false` if already
    /// `'completed'` or actively `'processing'` by another worker.
    pub fn try_acquire_consumed(
        &self,
        consumer: &str,
        event_key: &str,
        lease_secs: i64,
    ) -> Result<bool, String> {
        let lease_secs = lease_secs.max(1);
        let sql = format!(
            "INSERT INTO infra.consumed_events (consumer, event_key, status, lease_until, processed_at) \
             VALUES ({}, {}, 'processing', NOW() + make_interval(secs => {}), NOW()) \
             ON CONFLICT (consumer, event_key) DO UPDATE \
             SET status = 'processing', \
                 lease_until = NOW() + make_interval(secs => {}), \
                 processed_at = NOW() \
             WHERE infra.consumed_events.status = 'processing' \
               AND (infra.consumed_events.lease_until IS NULL OR infra.consumed_events.lease_until <= NOW()) \
             RETURNING event_key",
            pg_quote(consumer),
            pg_quote(event_key),
            lease_secs,
            lease_secs,
        );
        let rows = self.pg.query(&sql)?;
        Ok(!rows.is_empty())
    }

    /// Marks a consumed event as permanently completed for `(consumer, event_key)`.
    pub fn mark_consumed_completed(&self, consumer: &str, event_key: &str) -> Result<(), String> {
        let sql = format!(
            "INSERT INTO infra.consumed_events (consumer, event_key, status, lease_until, processed_at) \
             VALUES ({}, {}, 'completed', NULL, NOW()) \
             ON CONFLICT (consumer, event_key) DO UPDATE \
             SET status = 'completed', \
                 lease_until = NULL, \
                 processed_at = NOW()",
            pg_quote(consumer),
            pg_quote(event_key),
        );
        self.pg.execute(&sql)
    }

    /// Deletes a `'processing'` row so broker redelivery can retry consumption.
    pub fn release_consumed(&self, consumer: &str, event_key: &str) -> Result<(), String> {
        let sql = format!(
            "DELETE FROM infra.consumed_events \
             WHERE consumer = {} \
               AND event_key = {} \
               AND status = 'processing'",
            pg_quote(consumer),
            pg_quote(event_key),
        );
        self.pg.execute(&sql)
    }
}

fn format_uuid_list(ids: &[String]) -> String {
    ids.iter()
        .map(|id| format!("{}::uuid", pg_quote(id)))
        .collect::<Vec<_>>()
        .join(", ")
}
