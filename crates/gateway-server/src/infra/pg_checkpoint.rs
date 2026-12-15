//! PostgreSQL-backed `GraphCheckpointStore` persisted to `checkpoint.checkpoints`.

use ai_runtime::graph::{GraphCheckpointStore, GraphRunStatus, ThreadGraphSnapshot};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::pg::{PgClient, PgRow};

pub const GATEWAY_CHECKPOINT_NS: &str = "gateway_turn";
const CHECKPOINT_TYPE: &str = "gateway_snapshot_v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CheckpointPayload {
    run_id: String,
    status: String,
    current_node: String,
    next_nodes: Vec<String>,
    visited_nodes: Vec<String>,
    values_json: String,
    updated_at_epoch: u64,
}

impl CheckpointPayload {
    fn from_snapshot(s: &ThreadGraphSnapshot) -> Self {
        Self {
            run_id: s.run_id.clone(),
            status: s.status.as_str().to_string(),
            current_node: s.current_node.clone(),
            next_nodes: s.next_nodes.clone(),
            visited_nodes: s.visited_nodes.clone(),
            values_json: s.values_json.clone(),
            updated_at_epoch: s.updated_at_epoch,
        }
    }

    fn into_snapshot(self, thread_id: String, checkpoint_id: String) -> ThreadGraphSnapshot {
        ThreadGraphSnapshot {
            thread_id,
            run_id: self.run_id,
            checkpoint_id,
            status: parse_run_status(&self.status),
            current_node: self.current_node,
            next_nodes: self.next_nodes,
            visited_nodes: self.visited_nodes,
            values_json: self.values_json,
            updated_at_epoch: self.updated_at_epoch,
        }
    }
}

fn parse_run_status(raw: &str) -> GraphRunStatus {
    match raw {
        "running" => GraphRunStatus::Running,
        "completed" => GraphRunStatus::Completed,
        "interrupted" => GraphRunStatus::Interrupted,
        "cancelled" => GraphRunStatus::Cancelled,
        _ => GraphRunStatus::Error,
    }
}

/// PostgreSQL-persisted checkpoint store (`checkpoint.checkpoints`).
/// Strictly backed by PostgreSQL without any in-memory mirror or fallback.
#[derive(Debug, Clone)]
pub struct PgCheckpointStore {
    pg: PgClient,
}

impl PgCheckpointStore {
    pub async fn new(pg: PgClient) -> Self {
        if let Err(err) = pg
            .execute_params("CREATE SCHEMA IF NOT EXISTS checkpoint", &[])
            .await
        {
            eprintln!("[pg_checkpoint] ensure schema failed: {}", err);
        }
        if let Err(err) = pg
            .execute_params(
                "CREATE TABLE IF NOT EXISTS checkpoint.checkpoints ( \
                     thread_id text NOT NULL, \
                     checkpoint_ns text NOT NULL DEFAULT '', \
                     checkpoint_id text NOT NULL, \
                     parent_checkpoint_id text, \
                     type text, \
                     checkpoint jsonb NOT NULL, \
                     metadata jsonb NOT NULL DEFAULT '{}', \
                     PRIMARY KEY (thread_id, checkpoint_ns, checkpoint_id) \
                 )",
                &[],
            )
            .await
        {
            eprintln!("[pg_checkpoint] ensure table failed: {}", err);
        }
        Self { pg }
    }

    async fn latest_checkpoint_id(&self, thread_id: &str) -> Option<String> {
        let sql = "SELECT checkpoint_id \
             FROM checkpoint.checkpoints \
             WHERE thread_id = $1 \
               AND checkpoint_ns = $2 \
             ORDER BY COALESCE((metadata->>'updated_at_epoch')::bigint, 0) DESC, checkpoint_id DESC \
             LIMIT 1";
        match self
            .pg
            .query_params(sql, &[&thread_id, &GATEWAY_CHECKPOINT_NS])
            .await
        {
            Ok(rows) => rows
                .into_iter()
                .next()
                .and_then(|row| row.get("checkpoint_id").map(str::to_string)),
            Err(err) => {
                eprintln!(
                    "[pg_checkpoint] latest_checkpoint_id failed for thread={}: {}",
                    thread_id, err
                );
                None
            }
        }
    }

    /// Returns the most recent checkpoint snapshot for `thread_id` from PostgreSQL.
    pub async fn latest_snapshot(&self, thread_id: &str) -> Option<ThreadGraphSnapshot> {
        let sql = "SELECT thread_id, checkpoint_id, checkpoint::text AS checkpoint_json \
             FROM checkpoint.checkpoints \
             WHERE thread_id = $1 \
               AND checkpoint_ns = $2 \
             ORDER BY COALESCE((metadata->>'updated_at_epoch')::bigint, 0) DESC, checkpoint_id DESC \
             LIMIT 1";
        match self
            .pg
            .query_params(sql, &[&thread_id, &GATEWAY_CHECKPOINT_NS])
            .await
        {
            Ok(rows) => rows.into_iter().find_map(row_to_snapshot),
            Err(err) => {
                eprintln!(
                    "[pg_checkpoint] latest_snapshot failed for thread={}: {}",
                    thread_id, err
                );
                None
            }
        }
    }

    /// Lists up to `limit` most recent checkpoint snapshots for `thread_id` from PostgreSQL.
    pub async fn list_snapshots(&self, thread_id: &str, limit: usize) -> Vec<ThreadGraphSnapshot> {
        if limit == 0 {
            return Vec::new();
        }
        let limit_i64 = limit as i64;
        let sql = "SELECT thread_id, checkpoint_id, checkpoint::text AS checkpoint_json \
             FROM checkpoint.checkpoints \
             WHERE thread_id = $1 \
               AND checkpoint_ns = $2 \
             ORDER BY COALESCE((metadata->>'updated_at_epoch')::bigint, 0) DESC, checkpoint_id DESC \
             LIMIT $3";
        match self
            .pg
            .query_params(sql, &[&thread_id, &GATEWAY_CHECKPOINT_NS, &limit_i64])
            .await
        {
            Ok(rows) => rows.into_iter().filter_map(row_to_snapshot).collect(),
            Err(err) => {
                eprintln!(
                    "[pg_checkpoint] list_snapshots failed for thread={}: {}",
                    thread_id, err
                );
                Vec::new()
            }
        }
    }

    /// Native async persistence of a checkpoint snapshot into PostgreSQL.
    pub async fn save_snapshot_async(&self, snapshot: ThreadGraphSnapshot) {
        let parent_id = self
            .latest_checkpoint_id(&snapshot.thread_id)
            .await
            .filter(|prev_id| prev_id != &snapshot.checkpoint_id);

        let payload = CheckpointPayload::from_snapshot(&snapshot);
        let checkpoint_json = match serde_json::to_string(&payload) {
            Ok(s) => s,
            Err(err) => {
                eprintln!(
                    "[pg_checkpoint] serialize checkpoint failed for thread={}: {}",
                    snapshot.thread_id, err
                );
                return;
            }
        };
        let metadata_json = json!({
            "source": "gateway_server",
            "run_id": snapshot.run_id,
            "status": snapshot.status.as_str(),
            "current_node": snapshot.current_node,
            "updated_at_epoch": snapshot.updated_at_epoch,
        })
        .to_string();

        let parent_opt = parent_id.as_deref();
        let sql = "INSERT INTO checkpoint.checkpoints \
                (thread_id, checkpoint_ns, checkpoint_id, parent_checkpoint_id, type, checkpoint, metadata) \
             VALUES ($1, $2, $3, $4, $5, $6::jsonb, $7::jsonb) \
             ON CONFLICT (thread_id, checkpoint_ns, checkpoint_id) DO UPDATE \
             SET parent_checkpoint_id = EXCLUDED.parent_checkpoint_id, \
                 type = EXCLUDED.type, \
                 checkpoint = EXCLUDED.checkpoint, \
                 metadata = EXCLUDED.metadata";

        if let Err(err) = self
            .pg
            .execute_params(
                sql,
                &[
                    &snapshot.thread_id,
                    &GATEWAY_CHECKPOINT_NS,
                    &snapshot.checkpoint_id,
                    &parent_opt,
                    &CHECKPOINT_TYPE,
                    &checkpoint_json,
                    &metadata_json,
                ],
            )
            .await
        {
            eprintln!(
                "[pg_checkpoint] save_snapshot failed for thread={} ckpt={}: {}",
                snapshot.thread_id, snapshot.checkpoint_id, err
            );
        }
    }
}

impl GraphCheckpointStore for PgCheckpointStore {
    fn save_snapshot(&self, snapshot: ThreadGraphSnapshot) {
        let store = self.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                store.save_snapshot_async(snapshot).await;
            });
        } else if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            rt.block_on(store.save_snapshot_async(snapshot));
        } else {
            eprintln!(
                "[pg_checkpoint] save_snapshot skipped (no tokio runtime) for thread={}",
                snapshot.thread_id
            );
        }
    }

    fn get_latest(&self, thread_id: &str) -> Option<ThreadGraphSnapshot> {
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            tokio::task::block_in_place(|| handle.block_on(self.latest_snapshot(thread_id)))
        } else if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            rt.block_on(self.latest_snapshot(thread_id))
        } else {
            None
        }
    }
}

fn row_to_snapshot(row: PgRow) -> Option<ThreadGraphSnapshot> {
    let thread_id = row.get("thread_id")?.to_string();
    let checkpoint_id = row.get("checkpoint_id")?.to_string();
    let checkpoint_json = row.get("checkpoint_json")?;
    let payload: CheckpointPayload = serde_json::from_str(checkpoint_json).ok()?;
    Some(payload.into_snapshot(thread_id, checkpoint_id))
}
