//! PostgreSQL-backed `GraphCheckpointStore` persisted to `checkpoint.checkpoints`
//! with an automatic `InMemoryCheckpointStore` fallback when PostgreSQL is unavailable.

use ai_runtime::graph::{
    GraphCheckpointStore, GraphRunStatus, InMemoryCheckpointStore, ThreadGraphSnapshot,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::pg::{pg_opt_quote, pg_quote, PgClient, PgRow};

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

/// PostgreSQL-persisted checkpoint store (`checkpoint.checkpoints`) with
/// bounded in-memory fallback.
#[derive(Debug)]
pub struct PgCheckpointStore {
    pg: PgClient,
    fallback: InMemoryCheckpointStore,
}

impl PgCheckpointStore {
    pub fn new(pg: PgClient) -> Self {
        let _ = pg.execute(
            "CREATE SCHEMA IF NOT EXISTS checkpoint; \
             CREATE TABLE IF NOT EXISTS checkpoint.checkpoints ( \
                 thread_id text NOT NULL, \
                 checkpoint_ns text NOT NULL DEFAULT '', \
                 checkpoint_id text NOT NULL, \
                 parent_checkpoint_id text, \
                 type text, \
                 checkpoint jsonb NOT NULL, \
                 metadata jsonb NOT NULL DEFAULT '{}', \
                 PRIMARY KEY (thread_id, checkpoint_ns, checkpoint_id) \
             );",
        );
        Self {
            pg,
            fallback: InMemoryCheckpointStore::default(),
        }
    }

    pub fn with_fallback_capacity(pg: PgClient, max_entries: usize) -> Self {
        Self {
            pg,
            fallback: InMemoryCheckpointStore::new(max_entries),
        }
    }

    /// Returns the most recent checkpoint snapshot for `thread_id`, falling back
    /// to `InMemoryCheckpointStore` if PostgreSQL is unreachable or has no row.
    pub fn latest_snapshot(&self, thread_id: &str) -> Option<ThreadGraphSnapshot> {
        let sql = format!(
            "SELECT thread_id, checkpoint_id, checkpoint::text AS checkpoint_json \
             FROM checkpoint.checkpoints \
             WHERE thread_id = {} \
               AND checkpoint_ns = {} \
             ORDER BY COALESCE((metadata->>'updated_at_epoch')::bigint, 0) DESC, checkpoint_id DESC \
             LIMIT 1",
            pg_quote(thread_id),
            pg_quote(GATEWAY_CHECKPOINT_NS),
        );
        match self.pg.query(&sql) {
            Ok(rows) => {
                if let Some(snap) = rows.into_iter().find_map(row_to_snapshot) {
                    return Some(snap);
                }
                self.fallback.get_latest(thread_id)
            }
            Err(err) => {
                eprintln!(
                    "[pg_checkpoint] latest_snapshot fallback to memory for thread={}: {}",
                    thread_id, err
                );
                self.fallback.get_latest(thread_id)
            }
        }
    }

    /// Lists up to `limit` most recent checkpoint snapshots for `thread_id`.
    pub fn list_snapshots(&self, thread_id: &str, limit: usize) -> Vec<ThreadGraphSnapshot> {
        if limit == 0 {
            return Vec::new();
        }
        let sql = format!(
            "SELECT thread_id, checkpoint_id, checkpoint::text AS checkpoint_json \
             FROM checkpoint.checkpoints \
             WHERE thread_id = {} \
               AND checkpoint_ns = {} \
             ORDER BY COALESCE((metadata->>'updated_at_epoch')::bigint, 0) DESC, checkpoint_id DESC \
             LIMIT {}",
            pg_quote(thread_id),
            pg_quote(GATEWAY_CHECKPOINT_NS),
            limit,
        );
        match self.pg.query(&sql) {
            Ok(rows) => {
                let snapshots: Vec<ThreadGraphSnapshot> =
                    rows.into_iter().filter_map(row_to_snapshot).collect();
                if !snapshots.is_empty() {
                    return snapshots;
                }
                self.fallback.get_latest(thread_id).into_iter().collect()
            }
            Err(err) => {
                eprintln!(
                    "[pg_checkpoint] list_snapshots fallback to memory for thread={}: {}",
                    thread_id, err
                );
                self.fallback.get_latest(thread_id).into_iter().collect()
            }
        }
    }
}

impl GraphCheckpointStore for PgCheckpointStore {
    fn save_snapshot(&self, snapshot: ThreadGraphSnapshot) {
        let parent_id = self
            .fallback
            .get_latest(&snapshot.thread_id)
            .map(|prev| prev.checkpoint_id)
            .filter(|prev_id| prev_id != &snapshot.checkpoint_id);

        // Always keep local fallback warm so reads remain available on transient PG failures.
        self.fallback.save_snapshot(snapshot.clone());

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

        let sql = format!(
            "INSERT INTO checkpoint.checkpoints \
                (thread_id, checkpoint_ns, checkpoint_id, parent_checkpoint_id, type, checkpoint, metadata) \
             VALUES ({}, {}, {}, {}, {}, {}::jsonb, {}::jsonb) \
             ON CONFLICT (thread_id, checkpoint_ns, checkpoint_id) DO UPDATE \
             SET parent_checkpoint_id = EXCLUDED.parent_checkpoint_id, \
                 type = EXCLUDED.type, \
                 checkpoint = EXCLUDED.checkpoint, \
                 metadata = EXCLUDED.metadata",
            pg_quote(&snapshot.thread_id),
            pg_quote(GATEWAY_CHECKPOINT_NS),
            pg_quote(&snapshot.checkpoint_id),
            pg_opt_quote(parent_id.as_deref()),
            pg_quote(CHECKPOINT_TYPE),
            pg_quote(&checkpoint_json),
            pg_quote(&metadata_json),
        );

        if let Err(err) = self.pg.execute(&sql) {
            eprintln!(
                "[pg_checkpoint] save_snapshot fallback to memory for thread={} ckpt={}: {}",
                snapshot.thread_id, snapshot.checkpoint_id, err
            );
        }
    }

    fn get_latest(&self, thread_id: &str) -> Option<ThreadGraphSnapshot> {
        self.latest_snapshot(thread_id)
    }
}

fn row_to_snapshot(row: PgRow) -> Option<ThreadGraphSnapshot> {
    let thread_id = row.get("thread_id")?.to_string();
    let checkpoint_id = row.get("checkpoint_id")?.to_string();
    let checkpoint_json = row.get("checkpoint_json")?;
    let payload: CheckpointPayload = serde_json::from_str(checkpoint_json).ok()?;
    Some(payload.into_snapshot(thread_id, checkpoint_id))
}
