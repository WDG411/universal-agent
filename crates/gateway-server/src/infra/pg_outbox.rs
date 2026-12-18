//! PostgreSQL-backed transactional outbox and idempotent consumer ledger
//! (`infra.outbox_events` and `infra.consumed_events`).

use crate::pg::{PgClient, PgTx};

pub const OUTBOX_NOTIFY_CHANNEL: &str = "infra_outbox_ready";

pub(crate) fn validate_outbox_event_args(
    event_key: &str,
    routing_key: &str,
    payload_json: &str,
) -> Result<(), String> {
    if event_key.trim().is_empty() {
        return Err("outbox event_key cannot be empty".to_string());
    }
    if routing_key.trim().is_empty() {
        return Err("outbox routing_key cannot be empty".to_string());
    }
    let trimmed_payload = payload_json.trim();
    if trimmed_payload.is_empty()
        || serde_json::from_str::<serde_json::Value>(trimmed_payload).is_err()
    {
        return Err("outbox payload_json must be valid JSON".to_string());
    }
    Ok(())
}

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

    pub fn pg(&self) -> &PgClient {
        &self.pg
    }

    /// Enqueues an event idempotently (`ON CONFLICT (event_key) DO NOTHING`) and emits
    /// `pg_notify('infra_outbox_ready', event_key)` so the Outbox Relay wakes immediately.
    pub async fn enqueue_event(
        &self,
        event_key: &str,
        routing_key: &str,
        payload_json: &str,
    ) -> Result<(), String> {
        validate_outbox_event_args(event_key, routing_key, payload_json)?;
        let sql = "INSERT INTO infra.outbox_events (event_key, routing_key, payload) \
             VALUES ($1, $2, $3::jsonb) \
             ON CONFLICT (event_key) DO NOTHING";
        let inserted = self
            .pg
            .execute_params(sql, &[&event_key, &routing_key, &payload_json])
            .await?;
        if inserted > 0 {
            let _ = self
                .pg
                .execute_params(
                    "SELECT pg_notify($1, $2)",
                    &[&OUTBOX_NOTIFY_CHANNEL, &event_key],
                )
                .await;
        }
        Ok(())
    }

    /// Enqueues an outbox event inside an existing PostgreSQL transaction so the domain
    /// mutation and the outbox row commit or roll back atomically.
    pub async fn enqueue_event_in_tx(
        tx: &PgTx<'_>,
        event_key: &str,
        routing_key: &str,
        payload_json: &str,
    ) -> Result<bool, String> {
        validate_outbox_event_args(event_key, routing_key, payload_json)?;
        let sql = "INSERT INTO infra.outbox_events (event_key, routing_key, payload) \
             VALUES ($1, $2, $3::jsonb) \
             ON CONFLICT (event_key) DO NOTHING";
        let inserted = tx
            .execute_params(sql, &[&event_key, &routing_key, &payload_json])
            .await?;
        if inserted > 0 {
            let _ = tx
                .execute_params(
                    "SELECT pg_notify($1, $2)",
                    &[&OUTBOX_NOTIFY_CHANNEL, &event_key],
                )
                .await;
        }
        Ok(inserted > 0)
    }

    /// Atomically claims up to `batch_size` due or lease-expired outbox rows
    /// using `FOR UPDATE SKIP LOCKED`.
    pub async fn claim_batch(
        &self,
        batch_size: usize,
        lease_secs: i64,
    ) -> Result<Vec<PgOutboxRow>, String> {
        if batch_size == 0 {
            return Ok(Vec::new());
        }
        let limit_i64 = batch_size as i64;
        let lease_secs_f64 = lease_secs.max(1) as f64;
        let sql = "WITH claimed AS ( \
                SELECT id \
                FROM infra.outbox_events \
                WHERE (status = 'pending' AND available_at <= NOW()) \
                   OR (status = 'processing' AND (locked_until IS NULL OR locked_until <= NOW())) \
                ORDER BY available_at ASC, created_at ASC \
                LIMIT $1 \
                FOR UPDATE SKIP LOCKED \
             ) \
             UPDATE infra.outbox_events o \
             SET status = 'processing', \
                 locked_until = NOW() + make_interval(secs => $2) \
             FROM claimed \
             WHERE o.id = claimed.id \
             RETURNING o.id::text AS id, o.event_key, o.routing_key, \
                       o.payload::text AS payload_json, o.attempts";
        let rows = self
            .pg
            .query_params(sql, &[&limit_i64, &lease_secs_f64])
            .await?;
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
    pub async fn mark_published(&self, ids: &[String]) -> Result<(), String> {
        if ids.is_empty() {
            return Ok(());
        }
        let sql = "UPDATE infra.outbox_events \
             SET status = 'published', \
                 published_at = NOW(), \
                 locked_until = NULL, \
                 last_error = NULL \
             WHERE id = ANY($1::text[]::uuid[])";
        self.pg.execute_params(sql, &[&ids]).await.map(|_| ())
    }

    /// Increments `attempts`, applies exponential backoff (capped at 300s), and
    /// transitions to `'failed'` once `attempts + 1 >= max_attempts` (otherwise `'pending'`).
    pub async fn mark_retry_or_failed(
        &self,
        id: &str,
        max_attempts: i32,
        error: &str,
    ) -> Result<(), String> {
        let max_attempts = max_attempts.max(1);
        let sql = "UPDATE infra.outbox_events \
             SET attempts = attempts + 1, \
                 last_error = $1, \
                 locked_until = NULL, \
                 status = CASE WHEN attempts + 1 >= $2 THEN 'failed' ELSE 'pending' END, \
                 available_at = NOW() + make_interval(secs => LEAST(300, POWER(2, LEAST(attempts, 10))::int * 5)) \
             WHERE id = $3::uuid";
        self.pg
            .execute_params(sql, &[&error, &max_attempts, &id])
            .await
            .map(|_| ())
    }

    /// Releases active processing leases back to `'pending'`.
    pub async fn release_leases(&self, ids: &[String]) -> Result<(), String> {
        if ids.is_empty() {
            return Ok(());
        }
        let sql = "UPDATE infra.outbox_events \
             SET status = 'pending', \
                 locked_until = NULL \
             WHERE id = ANY($1::text[]::uuid[]) \
               AND status = 'processing'";
        self.pg.execute_params(sql, &[&ids]).await.map(|_| ())
    }

    /// Atomically acquires (or reclaims an expired) consumer processing lease.
    /// Returns `true` if this caller owns the lease, or `false` if already
    /// `'completed'` or actively `'processing'` by another worker.
    pub async fn try_acquire_consumed(
        &self,
        consumer: &str,
        event_key: &str,
        lease_secs: i64,
    ) -> Result<bool, String> {
        let lease_secs_f64 = lease_secs.max(1) as f64;
        let sql = "INSERT INTO infra.consumed_events (consumer, event_key, status, lease_until, processed_at) \
             VALUES ($1, $2, 'processing', NOW() + make_interval(secs => $3), NOW()) \
             ON CONFLICT (consumer, event_key) DO UPDATE \
             SET status = 'processing', \
                 lease_until = NOW() + make_interval(secs => $3), \
                 processed_at = NOW() \
             WHERE infra.consumed_events.status = 'processing' \
               AND (infra.consumed_events.lease_until IS NULL OR infra.consumed_events.lease_until <= NOW()) \
             RETURNING event_key";
        let rows = self
            .pg
            .query_params(sql, &[&consumer, &event_key, &lease_secs_f64])
            .await?;
        Ok(!rows.is_empty())
    }

    /// Marks a consumed event as permanently completed for `(consumer, event_key)`.
    pub async fn mark_consumed_completed(&self, consumer: &str, event_key: &str) -> Result<(), String> {
        let sql = "INSERT INTO infra.consumed_events (consumer, event_key, status, lease_until, processed_at) \
             VALUES ($1, $2, 'completed', NULL, NOW()) \
             ON CONFLICT (consumer, event_key) DO UPDATE \
             SET status = 'completed', \
                 lease_until = NULL, \
                 processed_at = NOW()";
        self.pg
            .execute_params(sql, &[&consumer, &event_key])
            .await
            .map(|_| ())
    }

    /// Deletes a `'processing'` row so broker redelivery can retry consumption.
    pub async fn release_consumed(&self, consumer: &str, event_key: &str) -> Result<(), String> {
        let sql = "DELETE FROM infra.consumed_events \
             WHERE consumer = $1 \
               AND event_key = $2 \
               AND status = 'processing'";
        self.pg
            .execute_params(sql, &[&consumer, &event_key])
            .await
            .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_outbox_event_args_accepts_valid_json_and_rejects_invalid_inputs() {
        assert!(validate_outbox_event_args(
            "cleanup:doc:d1",
            "q.resource.cleanup",
            r#"{"event_key":"cleanup:doc:d1","doc_id":"d1"}"#,
        )
        .is_ok());
        assert!(validate_outbox_event_args("   ", "q.resource.cleanup", "{}").is_err());
        assert!(validate_outbox_event_args("k1", "", "{}").is_err());
        assert!(validate_outbox_event_args("k1", "q.resource.cleanup", "not-json").is_err());
        assert!(validate_outbox_event_args("k1", "q.resource.cleanup", "   ").is_err());
        assert_eq!(OUTBOX_NOTIFY_CHANNEL, "infra_outbox_ready");
    }
}
