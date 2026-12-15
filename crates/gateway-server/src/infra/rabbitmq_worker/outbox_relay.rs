//! Event-driven PostgreSQL Transactional Outbox Relay (`LISTEN infra_outbox_ready`).
//!
//! Uses a dedicated non-pooled `tokio-postgres` LISTEN connection to wake the relay
//! immediately on new `infra.outbox_events` inserts, eliminating high-frequency 500ms
//! SQL polling while preserving a 30s safety reconcile sweep for delayed retry rows.

use std::sync::Arc;
use std::time::Duration;

use lapin::options::{BasicPublishOptions, ConfirmSelectOptions};
use lapin::{BasicProperties, Channel, Connection, ConnectionProperties};
use tokio::sync::{watch, Notify};

use crate::infra::pg_outbox::{PgOutboxStore, OUTBOX_NOTIFY_CHANNEL};

use super::{
    declare_topology, EXCHANGE_EVENTS, OUTBOX_BATCH_SIZE, OUTBOX_LEASE_SECS, OUTBOX_MAX_ATTEMPTS,
    RECONNECT_MAX_BACKOFF_SECS, RECONNECT_MIN_BACKOFF_SECS,
};

const OUTBOX_FALLBACK_RECONCILE_SECS: u64 = 30;
const OUTBOX_ERROR_BACKOFF_SECS: u64 = 2;

pub(super) async fn supervise_outbox_relay(
    amqp_url: String,
    outbox: PgOutboxStore,
    mut shutdown: watch::Receiver<bool>,
) {
    let wakeup = Arc::new(Notify::new());
    let listen_handle = tokio::spawn(supervise_pg_outbox_listener(
        outbox.clone(),
        wakeup.clone(),
        shutdown.clone(),
    ));

    let mut backoff_secs = RECONNECT_MIN_BACKOFF_SECS;
    while !*shutdown.borrow() {
        let connect_res = tokio::select! {
            _ = shutdown.changed() => break,
            res = Connection::connect(&amqp_url, ConnectionProperties::default()) => res,
        };
        match connect_res {
            Ok(conn) => {
                backoff_secs = RECONNECT_MIN_BACKOFF_SECS;
                let res = async {
                    let channel = conn
                        .create_channel()
                        .await
                        .map_err(|e| format!("create relay channel failed: {e}"))?;
                    declare_topology(&channel).await?;
                    channel
                        .confirm_select(ConfirmSelectOptions::default())
                        .await
                        .map_err(|e| format!("enable publisher confirms failed: {e}"))?;
                    eprintln!(
                        "[rabbitmq-workers][outbox_relay] connected (event-driven LISTEN {}, {}s fallback sweep)",
                        OUTBOX_NOTIFY_CHANNEL, OUTBOX_FALLBACK_RECONCILE_SECS
                    );
                    run_outbox_relay(channel, outbox.clone(), wakeup.clone(), shutdown.clone()).await
                }
                .await;
                if *shutdown.borrow() {
                    let _ = conn.close(200, "shutdown").await;
                    break;
                }
                if let Err(err) = res {
                    eprintln!(
                        "[rabbitmq-workers][outbox_relay] ended: {err}; reconnecting in {backoff_secs}s"
                    );
                }
            }
            Err(err) => {
                eprintln!(
                    "[rabbitmq-workers][outbox_relay] connect failed: {err}; retrying in {backoff_secs}s"
                );
            }
        }
        tokio::select! {
            _ = shutdown.changed() => break,
            _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
        }
        backoff_secs = (backoff_secs * 2).min(RECONNECT_MAX_BACKOFF_SECS);
    }

    listen_handle.abort();
    let _ = listen_handle.await;
    eprintln!("[rabbitmq-workers][outbox_relay] stopped cleanly");
}

async fn supervise_pg_outbox_listener(
    outbox: PgOutboxStore,
    wakeup: Arc<Notify>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut backoff_secs = RECONNECT_MIN_BACKOFF_SECS;
    while !*shutdown.borrow() {
        let conn_res = tokio::select! {
            _ = shutdown.changed() => break,
            res = outbox.pg().connect_listen_channel(OUTBOX_NOTIFY_CHANNEL) => res,
        };
        match conn_res {
            Ok((_client, mut rx)) => {
                backoff_secs = RECONNECT_MIN_BACKOFF_SECS;
                // Trigger an immediate sweep on (re)connect in case notifications occurred offline.
                wakeup.notify_one();
                loop {
                    tokio::select! {
                        _ = shutdown.changed() => return,
                        msg = rx.recv() => match msg {
                            Some(_) => wakeup.notify_one(),
                            None => break,
                        }
                    }
                }
            }
            Err(err) => {
                eprintln!(
                    "[rabbitmq-workers][outbox_listener] PG LISTEN {} failed: {err}; retrying in {backoff_secs}s",
                    OUTBOX_NOTIFY_CHANNEL
                );
            }
        }
        tokio::select! {
            _ = shutdown.changed() => break,
            _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
        }
        backoff_secs = (backoff_secs * 2).min(RECONNECT_MAX_BACKOFF_SECS);
    }
}

async fn run_outbox_relay(
    channel: Channel,
    outbox: PgOutboxStore,
    wakeup: Arc<Notify>,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), String> {
    let reconcile_interval = Duration::from_secs(OUTBOX_FALLBACK_RECONCILE_SECS);
    let error_backoff = Duration::from_secs(OUTBOX_ERROR_BACKOFF_SECS);

    while !*shutdown.borrow() {
        let claimed = outbox
            .claim_batch(OUTBOX_BATCH_SIZE, OUTBOX_LEASE_SECS)
            .await;

        let rows = match claimed {
            Ok(rows) => rows,
            Err(err) => {
                eprintln!("[rabbitmq-workers][outbox_relay] claim_batch failed: {err}");
                tokio::select! {
                    _ = shutdown.changed() => break,
                    _ = tokio::time::sleep(error_backoff) => continue,
                }
            }
        };

        if rows.is_empty() {
            tokio::select! {
                _ = shutdown.changed() => break,
                _ = wakeup.notified() => continue,
                _ = tokio::time::sleep(reconcile_interval) => continue,
            }
        }

        let mut published_ids: Vec<String> = Vec::with_capacity(rows.len());
        let mut rejected_rows: Vec<(String, String)> = Vec::new();
        let mut release_ids: Vec<String> = Vec::new();
        let mut connection_err: Option<String> = None;

        for (idx, row) in rows.iter().enumerate() {
            let props = BasicProperties::default()
                .with_delivery_mode(2)
                .with_content_type("application/json".into());

            let publish_confirm = match channel
                .basic_publish(
                    EXCHANGE_EVENTS,
                    &row.routing_key,
                    BasicPublishOptions::default(),
                    row.payload_json.as_bytes(),
                    props,
                )
                .await
            {
                Ok(confirm) => confirm,
                Err(err) => {
                    release_ids.extend(rows[idx..].iter().map(|r| r.id.clone()));
                    connection_err = Some(format!("basic_publish failed: {err}"));
                    break;
                }
            };

            match publish_confirm.await {
                Ok(confirmation) => {
                    if confirmation.is_nack() {
                        rejected_rows.push((
                            row.id.clone(),
                            format!("broker nacked routing_key={}", row.routing_key),
                        ));
                    } else {
                        published_ids.push(row.id.clone());
                    }
                }
                Err(err) => {
                    release_ids.extend(rows[idx..].iter().map(|r| r.id.clone()));
                    connection_err = Some(format!("publisher confirm failed: {err}"));
                    break;
                }
            }
        }

        if !published_ids.is_empty() {
            if let Err(err) = outbox.mark_published(&published_ids).await {
                eprintln!("[rabbitmq-workers] outbox mark_published failed: {err}");
            }
        }
        for (id, err_msg) in rejected_rows {
            if let Err(err) = outbox
                .mark_retry_or_failed(&id, OUTBOX_MAX_ATTEMPTS, &err_msg)
                .await
            {
                eprintln!("[rabbitmq-workers] outbox mark_retry_or_failed({id}) failed: {err}");
            }
        }
        if !release_ids.is_empty() {
            if let Err(err) = outbox.release_leases(&release_ids).await {
                eprintln!("[rabbitmq-workers] outbox release_leases failed: {err}");
            }
        }

        if let Some(err) = connection_err {
            return Err(err);
        }

        // Only wait when we drained a partial batch; full batches loop immediately.
        if rows.len() < OUTBOX_BATCH_SIZE {
            tokio::select! {
                _ = shutdown.changed() => break,
                _ = wakeup.notified() => {}
                _ = tokio::time::sleep(reconcile_interval) => {}
            }
        }
    }
    Ok(())
}
