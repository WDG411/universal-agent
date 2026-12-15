//! Pure-Rust LangGraph-inspired microkernel state graph (`StateGraph<S>`).
//!
//! Preserves the high-value engineering primitives of LangGraph without heavy
//! external frameworks or global write locks:
//! - Strongly-typed shared `S` state passed across `GraphNode<S>` implementations
//! - Explicit conditional routing via `NextAction` (`Next`, `WaitForApproval`, `Finish`, `Abort`)
//! - Cycle protection (`max_steps`) and cooperative cancellation (`AtomicBool`)
//! - Thread-scoped checkpoint snapshots (`GraphCheckpointStore`) powering both
//!   live SSE `state_update` frames and `GET /api/chat-thread/state`
//! - Built-in turn routing graph (`build_turn_routing_graph`) that enforces
//!   `disable_thinking = true` and zero-RAG/zero-tool fast path for voice turns.

use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

fn push_json_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str(r#"\""#),
            '\\' => out.push_str(r#"\\"#),
            '\n' => out.push_str(r#"\n"#),
            '\r' => out.push_str(r#"\r"#),
            '\t' => out.push_str(r#"\t"#),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

static CHECKPOINT_SEQ: AtomicU64 = AtomicU64::new(1);

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn next_checkpoint_id(run_id: &str, step: usize) -> String {
    let seq = CHECKPOINT_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("ckpt_{}_{}_{}", run_id, step, seq)
}

/// Control-flow directive returned by each `GraphNode`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NextAction {
    /// Transition to the named next node.
    Next(&'static str),
    /// Pause graph execution for Human-in-the-Loop (HITL) approval.
    WaitForApproval {
        interrupt_id: String,
        prompt: String,
    },
    /// Complete graph execution cleanly.
    Finish,
    /// Abort graph execution with a reason.
    Abort(String),
}

/// Execution errors returned by `StateGraph`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphError {
    MissingEntryNode,
    UnknownNode(String),
    MaxStepsExceeded(usize),
    Cancelled,
    NodeFailed { node: String, message: String },
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GraphError::MissingEntryNode => write!(f, "state graph has no entry node configured"),
            GraphError::UnknownNode(id) => write!(f, "unknown graph node: {}", id),
            GraphError::MaxStepsExceeded(max) => {
                write!(f, "state graph exceeded max_steps ({})", max)
            }
            GraphError::Cancelled => write!(f, "state graph execution cancelled"),
            GraphError::NodeFailed { node, message } => {
                write!(f, "graph node `{}` failed: {}", node, message)
            }
        }
    }
}

impl std::error::Error for GraphError {}

/// Lifecycle status of a graph run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphRunStatus {
    Running,
    Completed,
    Interrupted,
    Cancelled,
    Error,
}

impl GraphRunStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            GraphRunStatus::Running => "running",
            GraphRunStatus::Completed => "completed",
            GraphRunStatus::Interrupted => "interrupted",
            GraphRunStatus::Cancelled => "cancelled",
            GraphRunStatus::Error => "error",
        }
    }
}

/// Structured event emitted during graph execution for SSE & telemetry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphEvent {
    NodeEntered {
        run_id: String,
        node: String,
        step: usize,
    },
    NodeExited {
        run_id: String,
        node: String,
        next: String,
        step: usize,
    },
    StateUpdated {
        run_id: String,
        checkpoint_id: String,
        current_node: String,
        next_nodes: Vec<String>,
        values_json: String,
    },
    Interrupted {
        run_id: String,
        interrupt_id: String,
        node: String,
        prompt: String,
    },
}

/// Runtime context passed into each `GraphNode`.
pub struct GraphContext<'a> {
    pub thread_id: &'a str,
    pub run_id: &'a str,
    pub step: usize,
    pub cancel: &'a AtomicBool,
}

impl<'a> GraphContext<'a> {
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// Single executable unit in a `StateGraph<S>`.
pub trait GraphNode<S>: Send + Sync {
    fn id(&self) -> &'static str;
    fn run(&self, state: &mut S, ctx: &GraphContext<'_>) -> Result<NextAction, GraphError>;
}

/// Final outcome of a `StateGraph::execute` or `StateGraph::resume` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphOutcome {
    pub status: GraphRunStatus,
    pub steps: usize,
    pub last_node: String,
    pub next_nodes: Vec<String>,
    pub visited_nodes: Vec<String>,
    pub checkpoint_id: String,
    pub interrupt_id: Option<String>,
    pub last_snapshot: Option<ThreadGraphSnapshot>,
}

/// Thread-level persisted/in-memory checkpoint snapshot for `GET /api/chat-thread/state`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadGraphSnapshot {
    pub thread_id: String,
    pub run_id: String,
    pub checkpoint_id: String,
    pub status: GraphRunStatus,
    pub current_node: String,
    pub next_nodes: Vec<String>,
    pub visited_nodes: Vec<String>,
    pub values_json: String,
    pub updated_at_epoch: u64,
}

impl ThreadGraphSnapshot {
    /// Serializes into the exact JSON contract expected by `GET /api/chat-thread/state`.
    pub fn to_state_response_json(&self) -> String {
        let mut out = String::with_capacity(self.values_json.len() + 192);
        out.push_str(r#"{"thread_id":"#);
        push_json_string(&mut out, &self.thread_id);
        out.push_str(r#","next_nodes":["#);
        for (i, n) in self.next_nodes.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_json_string(&mut out, n);
        }
        out.push_str(r#"],"checkpoint_id":"#);
        push_json_string(&mut out, &self.checkpoint_id);
        out.push_str(r#","values":"#);
        out.push_str(&self.values_json);
        out.push('}');
        out
    }
}

/// Async storage abstraction for saving and querying latest thread graph checkpoints.
#[async_trait::async_trait]
pub trait GraphCheckpointStore: Send + Sync {
    async fn save_snapshot(&self, snapshot: ThreadGraphSnapshot) -> Result<(), String>;
    async fn get_latest(&self, thread_id: &str) -> Option<ThreadGraphSnapshot>;
}

/// Compiled pure-Rust state graph executor.
pub struct StateGraph<S> {
    entry: &'static str,
    max_steps: usize,
    nodes: HashMap<&'static str, Arc<dyn GraphNode<S>>>,
}

/// Fluent builder for `StateGraph<S>`.
pub struct StateGraphBuilder<S> {
    entry: Option<&'static str>,
    max_steps: usize,
    nodes: HashMap<&'static str, Arc<dyn GraphNode<S>>>,
}

impl<S> Default for StateGraphBuilder<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S> StateGraphBuilder<S> {
    pub fn new() -> Self {
        Self {
            entry: None,
            max_steps: 16,
            nodes: HashMap::new(),
        }
    }

    pub fn add_node<N: GraphNode<S> + 'static>(mut self, node: N) -> Self {
        self.nodes.insert(node.id(), Arc::new(node));
        self
    }

    pub fn entry(mut self, node_id: &'static str) -> Self {
        self.entry = Some(node_id);
        self
    }

    pub fn max_steps(mut self, max_steps: usize) -> Self {
        self.max_steps = max_steps.max(1);
        self
    }

    pub fn build(self) -> Result<StateGraph<S>, GraphError> {
        let entry = self.entry.ok_or(GraphError::MissingEntryNode)?;
        if !self.nodes.contains_key(entry) {
            return Err(GraphError::UnknownNode(entry.to_string()));
        }
        Ok(StateGraph {
            entry,
            max_steps: self.max_steps,
            nodes: self.nodes,
        })
    }
}

impl<S> StateGraph<S> {
    /// Executes the graph from its configured entry node.
    pub fn execute<F, E>(
        &self,
        thread_id: &str,
        run_id: &str,
        state: &mut S,
        cancel: &AtomicBool,
        snapshot_values: F,
        on_event: E,
    ) -> Result<GraphOutcome, GraphError>
    where
        F: Fn(&S, &[String], GraphRunStatus) -> String,
        E: FnMut(GraphEvent),
    {
        self.execute_from(
            self.entry,
            thread_id,
            run_id,
            state,
            cancel,
            snapshot_values,
            on_event,
        )
    }

    /// Resumes graph execution from a specific node (e.g. after HITL approval).
    #[allow(clippy::too_many_arguments)]
    pub fn execute_from<F, E>(
        &self,
        start_node: &'static str,
        thread_id: &str,
        run_id: &str,
        state: &mut S,
        cancel: &AtomicBool,
        snapshot_values: F,
        mut on_event: E,
    ) -> Result<GraphOutcome, GraphError>
    where
        F: Fn(&S, &[String], GraphRunStatus) -> String,
        E: FnMut(GraphEvent),
    {
        let mut current = start_node;
        let mut visited_nodes: Vec<String> = Vec::new();
        let mut step = 0usize;

        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(GraphError::Cancelled);
            }
            if step >= self.max_steps {
                return Err(GraphError::MaxStepsExceeded(self.max_steps));
            }
            let node = self
                .nodes
                .get(current)
                .ok_or_else(|| GraphError::UnknownNode(current.to_string()))?;

            step += 1;
            visited_nodes.push(current.to_string());
            on_event(GraphEvent::NodeEntered {
                run_id: run_id.to_string(),
                node: current.to_string(),
                step,
            });

            let ctx = GraphContext {
                thread_id,
                run_id,
                step,
                cancel,
            };
            let action = node.run(state, &ctx)?;

            match action {
                NextAction::Next(next_id) => {
                    if !self.nodes.contains_key(next_id) {
                        return Err(GraphError::UnknownNode(next_id.to_string()));
                    }
                    let ckpt_id = next_checkpoint_id(run_id, step);
                    let next_nodes = vec![next_id.to_string()];
                    let values_json = snapshot_values(state, &visited_nodes, GraphRunStatus::Running);
                    on_event(GraphEvent::NodeExited {
                        run_id: run_id.to_string(),
                        node: current.to_string(),
                        next: next_id.to_string(),
                        step,
                    });
                    on_event(GraphEvent::StateUpdated {
                        run_id: run_id.to_string(),
                        checkpoint_id: ckpt_id.clone(),
                        current_node: current.to_string(),
                        next_nodes: next_nodes.clone(),
                        values_json: values_json.clone(),
                    });

                    current = next_id;
                }
                NextAction::WaitForApproval {
                    interrupt_id,
                    prompt,
                } => {
                    let ckpt_id = next_checkpoint_id(run_id, step);
                    let next_nodes = vec![current.to_string()];
                    let values_json =
                        snapshot_values(state, &visited_nodes, GraphRunStatus::Interrupted);
                    on_event(GraphEvent::Interrupted {
                        run_id: run_id.to_string(),
                        interrupt_id: interrupt_id.clone(),
                        node: current.to_string(),
                        prompt,
                    });
                    on_event(GraphEvent::StateUpdated {
                        run_id: run_id.to_string(),
                        checkpoint_id: ckpt_id.clone(),
                        current_node: current.to_string(),
                        next_nodes: next_nodes.clone(),
                        values_json: values_json.clone(),
                    });
                    let snapshot = ThreadGraphSnapshot {
                        thread_id: thread_id.to_string(),
                        run_id: run_id.to_string(),
                        checkpoint_id: ckpt_id.clone(),
                        status: GraphRunStatus::Interrupted,
                        current_node: current.to_string(),
                        next_nodes: next_nodes.clone(),
                        visited_nodes: visited_nodes.clone(),
                        values_json,
                        updated_at_epoch: now_epoch_secs(),
                    };
                    return Ok(GraphOutcome {
                        status: GraphRunStatus::Interrupted,
                        steps: step,
                        last_node: current.to_string(),
                        next_nodes,
                        visited_nodes,
                        checkpoint_id: ckpt_id,
                        interrupt_id: Some(interrupt_id),
                        last_snapshot: Some(snapshot),
                    });
                }
                NextAction::Finish => {
                    let ckpt_id = next_checkpoint_id(run_id, step);
                    let values_json =
                        snapshot_values(state, &visited_nodes, GraphRunStatus::Completed);
                    on_event(GraphEvent::NodeExited {
                        run_id: run_id.to_string(),
                        node: current.to_string(),
                        next: "__end__".to_string(),
                        step,
                    });
                    on_event(GraphEvent::StateUpdated {
                        run_id: run_id.to_string(),
                        checkpoint_id: ckpt_id.clone(),
                        current_node: current.to_string(),
                        next_nodes: Vec::new(),
                        values_json: values_json.clone(),
                    });
                    let snapshot = ThreadGraphSnapshot {
                        thread_id: thread_id.to_string(),
                        run_id: run_id.to_string(),
                        checkpoint_id: ckpt_id.clone(),
                        status: GraphRunStatus::Completed,
                        current_node: current.to_string(),
                        next_nodes: Vec::new(),
                        visited_nodes: visited_nodes.clone(),
                        values_json,
                        updated_at_epoch: now_epoch_secs(),
                    };
                    return Ok(GraphOutcome {
                        status: GraphRunStatus::Completed,
                        steps: step,
                        last_node: current.to_string(),
                        next_nodes: Vec::new(),
                        visited_nodes,
                        checkpoint_id: ckpt_id,
                        interrupt_id: None,
                        last_snapshot: Some(snapshot),
                    });
                }
                NextAction::Abort(reason) => {
                    return Err(GraphError::NodeFailed {
                        node: current.to_string(),
                        message: reason,
                    });
                }
            }
        }
    }
}

// ============================================================================
// Built-in Turn Routing Graph (`router` -> `voice_fast` | `chitchat` | `rag` | `normal`)
// ============================================================================

/// Selected execution route for a user turn.
mod routing;
pub use routing::{build_turn_routing_graph, TurnGraphState, TurnRoute};

#[cfg(test)]
mod tests;
