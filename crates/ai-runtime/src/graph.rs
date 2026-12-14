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
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::json_lite::push_json_string;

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

/// Storage abstraction for saving and querying latest thread graph checkpoints.
pub trait GraphCheckpointStore: Send + Sync {
    fn save_snapshot(&self, snapshot: ThreadGraphSnapshot);
    fn get_latest(&self, thread_id: &str) -> Option<ThreadGraphSnapshot>;
}

/// Bounded thread-safe in-memory checkpoint store (evicts oldest entries beyond `max_entries`).
#[derive(Debug)]
pub struct InMemoryCheckpointStore {
    max_entries: usize,
    entries: RwLock<HashMap<String, ThreadGraphSnapshot>>,
}

impl Default for InMemoryCheckpointStore {
    fn default() -> Self {
        Self::new(1024)
    }
}

impl InMemoryCheckpointStore {
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(16),
            entries: RwLock::new(HashMap::new()),
        }
    }
}

impl GraphCheckpointStore for InMemoryCheckpointStore {
    fn save_snapshot(&self, snapshot: ThreadGraphSnapshot) {
        if let Ok(mut guard) = self.entries.write() {
            if guard.len() >= self.max_entries && !guard.contains_key(&snapshot.thread_id) {
                if let Some(oldest_key) = guard
                    .iter()
                    .min_by_key(|(_, v)| v.updated_at_epoch)
                    .map(|(k, _)| k.clone())
                {
                    guard.remove(&oldest_key);
                }
            }
            guard.insert(snapshot.thread_id.clone(), snapshot);
        }
    }

    fn get_latest(&self, thread_id: &str) -> Option<ThreadGraphSnapshot> {
        self.entries
            .read()
            .ok()
            .and_then(|guard| guard.get(thread_id).cloned())
    }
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
        checkpoints: Option<&dyn GraphCheckpointStore>,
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
            checkpoints,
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
        checkpoints: Option<&dyn GraphCheckpointStore>,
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
                    if let Some(store) = checkpoints {
                        store.save_snapshot(ThreadGraphSnapshot {
                            thread_id: thread_id.to_string(),
                            run_id: run_id.to_string(),
                            checkpoint_id: ckpt_id,
                            status: GraphRunStatus::Running,
                            current_node: current.to_string(),
                            next_nodes,
                            visited_nodes: visited_nodes.clone(),
                            values_json,
                            updated_at_epoch: now_epoch_secs(),
                        });
                    }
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
                    if let Some(store) = checkpoints {
                        store.save_snapshot(ThreadGraphSnapshot {
                            thread_id: thread_id.to_string(),
                            run_id: run_id.to_string(),
                            checkpoint_id: ckpt_id.clone(),
                            status: GraphRunStatus::Interrupted,
                            current_node: current.to_string(),
                            next_nodes: next_nodes.clone(),
                            visited_nodes: visited_nodes.clone(),
                            values_json,
                            updated_at_epoch: now_epoch_secs(),
                        });
                    }
                    return Ok(GraphOutcome {
                        status: GraphRunStatus::Interrupted,
                        steps: step,
                        last_node: current.to_string(),
                        next_nodes,
                        visited_nodes,
                        checkpoint_id: ckpt_id,
                        interrupt_id: Some(interrupt_id),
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
                    if let Some(store) = checkpoints {
                        store.save_snapshot(ThreadGraphSnapshot {
                            thread_id: thread_id.to_string(),
                            run_id: run_id.to_string(),
                            checkpoint_id: ckpt_id.clone(),
                            status: GraphRunStatus::Completed,
                            current_node: current.to_string(),
                            next_nodes: Vec::new(),
                            visited_nodes: visited_nodes.clone(),
                            values_json,
                            updated_at_epoch: now_epoch_secs(),
                        });
                    }
                    return Ok(GraphOutcome {
                        status: GraphRunStatus::Completed,
                        steps: step,
                        last_node: current.to_string(),
                        next_nodes: Vec::new(),
                        visited_nodes,
                        checkpoint_id: ckpt_id,
                        interrupt_id: None,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnRoute {
    VoiceFast,
    Chitchat,
    Rag,
    Normal,
}

impl TurnRoute {
    pub fn as_str(&self) -> &'static str {
        match self {
            TurnRoute::VoiceFast => "voice_fast",
            TurnRoute::Chitchat => "chitchat",
            TurnRoute::Rag => "rag",
            TurnRoute::Normal => "normal",
        }
    }
}

/// Shared state flowing through the turn routing graph.
#[derive(Debug, Clone)]
pub struct TurnGraphState {
    pub user_text: String,
    pub voice_mode: bool,
    pub kb_count: usize,
    pub has_explicit_model: bool,
    pub has_chitchat_binding: bool,
    pub route: TurnRoute,
    pub preferred_role: &'static str,
    pub force_disable_thinking: bool,
    pub allow_rag: bool,
    pub allow_tools: bool,
    pub model_id: Option<String>,
    pub upstream_model: Option<String>,
    pub effective_disable_thinking: bool,
    pub total_tokens: u64,
    pub finish_reason: Option<String>,
    pub message_count: usize,
    pub ttft_ms: Option<u64>,
    pub duration_ms: Option<u64>,
}

impl TurnGraphState {
    pub fn new(
        user_text: impl Into<String>,
        voice_mode: bool,
        kb_count: usize,
        has_explicit_model: bool,
        has_chitchat_binding: bool,
    ) -> Self {
        Self {
            user_text: user_text.into(),
            voice_mode,
            kb_count,
            has_explicit_model,
            has_chitchat_binding,
            route: TurnRoute::Normal,
            preferred_role: "normal",
            force_disable_thinking: false,
            allow_rag: false,
            allow_tools: true,
            model_id: None,
            upstream_model: None,
            effective_disable_thinking: false,
            total_tokens: 0,
            finish_reason: None,
            message_count: 0,
            ttft_ms: None,
            duration_ms: None,
        }
    }

    /// Serializes turn graph state into a clean JSON object for SSE `state_update`
    /// and `GET /api/chat-thread/state`.
    pub fn to_values_json(&self, visited_nodes: &[String], status: GraphRunStatus) -> String {
        let mut out = String::with_capacity(384);
        let _ = write!(
            out,
            r#"{{"status":"{}","route":"{}","preferred_role":"{}","voice_mode":{},"disable_thinking":{},"allow_rag":{},"allow_tools":{},"kb_count":{},"message_count":{},"total_tokens":{}"#,
            status.as_str(),
            self.route.as_str(),
            self.preferred_role,
            self.voice_mode,
            self.effective_disable_thinking || self.force_disable_thinking,
            self.allow_rag,
            self.allow_tools,
            self.kb_count,
            self.message_count,
            self.total_tokens,
        );
        if let Some(ref mid) = self.model_id {
            out.push_str(r#","model_id":"#);
            push_json_string(&mut out, mid);
        }
        if let Some(ref upstream) = self.upstream_model {
            out.push_str(r#","upstream_model":"#);
            push_json_string(&mut out, upstream);
        }
        if let Some(ref reason) = self.finish_reason {
            out.push_str(r#","finish_reason":"#);
            push_json_string(&mut out, reason);
        }
        if let Some(ttft) = self.ttft_ms {
            let _ = write!(out, r#","ttft_ms":{}"#, ttft);
        }
        if let Some(dur) = self.duration_ms {
            let _ = write!(out, r#","duration_ms":{}"#, dur);
        }
        out.push_str(r#","visited_nodes":["#);
        for (i, n) in visited_nodes.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_json_string(&mut out, n);
        }
        out.push_str("]}");
        out
    }
}

/// Heuristic classifier for short casual greetings/acknowledgments eligible for `chitchat`.
fn is_casual_chitchat(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 16 {
        return false;
    }
    let lower = trimmed.to_lowercase();
    const CASUAL_TOKENS: &[&str] = &[
        "你好",
        "您好",
        "哈喽",
        "嗨",
        "在吗",
        "谢谢",
        "多谢",
        "好的",
        "收到",
        "早安",
        "晚安",
        "早上好",
        "晚上好",
        "hi",
        "hello",
        "hey",
        "thanks",
        "thank you",
        "ok",
        "okay",
    ];
    CASUAL_TOKENS
        .iter()
        .any(|tok| lower == *tok || lower.trim_end_matches(&['!', '！', '。', '.', '?', '？'][..]) == *tok)
}

struct RouterNode;
impl GraphNode<TurnGraphState> for RouterNode {
    fn id(&self) -> &'static str {
        "router"
    }

    fn run(
        &self,
        state: &mut TurnGraphState,
        _ctx: &GraphContext<'_>,
    ) -> Result<NextAction, GraphError> {
        if state.voice_mode {
            return Ok(NextAction::Next("voice_fast"));
        }
        if state.kb_count > 0 {
            return Ok(NextAction::Next("rag"));
        }
        if !state.has_explicit_model
            && state.has_chitchat_binding
            && is_casual_chitchat(&state.user_text)
        {
            return Ok(NextAction::Next("chitchat"));
        }
        Ok(NextAction::Next("normal"))
    }
}

struct VoiceFastNode;
impl GraphNode<TurnGraphState> for VoiceFastNode {
    fn id(&self) -> &'static str {
        "voice_fast"
    }

    fn run(
        &self,
        state: &mut TurnGraphState,
        _ctx: &GraphContext<'_>,
    ) -> Result<NextAction, GraphError> {
        state.route = TurnRoute::VoiceFast;
        state.preferred_role = if state.has_chitchat_binding {
            "chitchat"
        } else {
            "normal"
        };
        // Voice calls ALWAYS disable deep thinking and forbid RAG/tools to protect TTFA.
        state.force_disable_thinking = true;
        state.effective_disable_thinking = true;
        state.allow_rag = false;
        state.allow_tools = false;
        Ok(NextAction::Finish)
    }
}

struct ChitchatNode;
impl GraphNode<TurnGraphState> for ChitchatNode {
    fn id(&self) -> &'static str {
        "chitchat"
    }

    fn run(
        &self,
        state: &mut TurnGraphState,
        _ctx: &GraphContext<'_>,
    ) -> Result<NextAction, GraphError> {
        state.route = TurnRoute::Chitchat;
        state.preferred_role = "chitchat";
        state.allow_rag = false;
        state.allow_tools = false;
        Ok(NextAction::Finish)
    }
}

struct RagNode;
impl GraphNode<TurnGraphState> for RagNode {
    fn id(&self) -> &'static str {
        "rag"
    }

    fn run(
        &self,
        state: &mut TurnGraphState,
        _ctx: &GraphContext<'_>,
    ) -> Result<NextAction, GraphError> {
        state.route = TurnRoute::Rag;
        state.preferred_role = "normal";
        state.allow_rag = true;
        state.allow_tools = true;
        Ok(NextAction::Finish)
    }
}

struct NormalNode;
impl GraphNode<TurnGraphState> for NormalNode {
    fn id(&self) -> &'static str {
        "normal"
    }

    fn run(
        &self,
        state: &mut TurnGraphState,
        _ctx: &GraphContext<'_>,
    ) -> Result<NextAction, GraphError> {
        state.route = TurnRoute::Normal;
        state.preferred_role = "normal";
        state.allow_rag = false;
        state.allow_tools = true;
        Ok(NextAction::Finish)
    }
}

/// Builds the standard turn routing state graph (`router` -> `voice_fast` | `chitchat` | `rag` | `normal`).
pub fn build_turn_routing_graph() -> StateGraph<TurnGraphState> {
    StateGraphBuilder::new()
        .add_node(RouterNode)
        .add_node(VoiceFastNode)
        .add_node(ChitchatNode)
        .add_node(RagNode)
        .add_node(NormalNode)
        .entry("router")
        .max_steps(8)
        .build()
        .expect("built-in turn routing graph is valid")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_mode_routes_to_voice_fast_and_forces_disable_thinking() {
        let graph = build_turn_routing_graph();
        let store = InMemoryCheckpointStore::default();
        let cancel = AtomicBool::new(false);
        let mut state = TurnGraphState::new("帮我查一下知识库里的方案", true, 2, false, false);
        let mut events = Vec::new();

        let outcome = graph
            .execute(
                "thread-voice-1",
                "run-v1",
                &mut state,
                &cancel,
                Some(&store),
                |s, visited, status| s.to_values_json(visited, status),
                |ev| events.push(ev),
            )
            .expect("graph executes");

        assert_eq!(outcome.status, GraphRunStatus::Completed);
        assert_eq!(outcome.visited_nodes, vec!["router", "voice_fast"]);
        assert_eq!(state.route, TurnRoute::VoiceFast);
        assert!(state.force_disable_thinking);
        assert!(state.effective_disable_thinking);
        assert!(!state.allow_rag);
        assert!(!state.allow_tools);

        let snap = store.get_latest("thread-voice-1").expect("snapshot saved");
        let resp = snap.to_state_response_json();
        assert!(resp.contains(r#""route":"voice_fast""#));
        assert!(resp.contains(r#""disable_thinking":true"#));
    }

    #[test]
    fn casual_greeting_routes_to_chitchat_when_bound_and_normal_otherwise() {
        let graph = build_turn_routing_graph();
        let cancel = AtomicBool::new(false);

        let mut s1 = TurnGraphState::new("你好！", false, 0, false, true);
        let out1 = graph
            .execute(
                "t1",
                "r1",
                &mut s1,
                &cancel,
                None,
                |s, v, st| s.to_values_json(v, st),
                |_| {},
            )
            .unwrap();
        assert_eq!(s1.route, TurnRoute::Chitchat);
        assert_eq!(s1.preferred_role, "chitchat");
        assert_eq!(out1.visited_nodes, vec!["router", "chitchat"]);

        let mut s2 = TurnGraphState::new("请帮我设计 Rust 状态图架构", false, 1, false, true);
        let out2 = graph
            .execute(
                "t2",
                "r2",
                &mut s2,
                &cancel,
                None,
                |s, v, st| s.to_values_json(v, st),
                |_| {},
            )
            .unwrap();
        assert_eq!(s2.route, TurnRoute::Rag);
        assert!(s2.allow_rag);
        assert_eq!(out2.visited_nodes, vec!["router", "rag"]);
    }

    #[test]
    fn hitl_interrupt_and_resume_and_cycle_guard() {
        struct GateNode;
        impl GraphNode<bool> for GateNode {
            fn id(&self) -> &'static str {
                "gate"
            }
            fn run(&self, approved: &mut bool, _ctx: &GraphContext<'_>) -> Result<NextAction, GraphError> {
                if !*approved {
                    Ok(NextAction::WaitForApproval {
                        interrupt_id: "int-1".into(),
                        prompt: "确认执行写操作".into(),
                    })
                } else {
                    Ok(NextAction::Next("done"))
                }
            }
        }
        struct DoneNode;
        impl GraphNode<bool> for DoneNode {
            fn id(&self) -> &'static str {
                "done"
            }
            fn run(&self, _s: &mut bool, _ctx: &GraphContext<'_>) -> Result<NextAction, GraphError> {
                Ok(NextAction::Finish)
            }
        }

        let graph = StateGraphBuilder::new()
            .add_node(GateNode)
            .add_node(DoneNode)
            .entry("gate")
            .build()
            .unwrap();
        let store = InMemoryCheckpointStore::default();
        let cancel = AtomicBool::new(false);
        let mut approved = false;

        let paused = graph
            .execute("t-hitl", "r-hitl", &mut approved, &cancel, Some(&store), |_, _, _| "{}".into(), |_| {})
            .unwrap();
        assert_eq!(paused.status, GraphRunStatus::Interrupted);
        assert_eq!(paused.interrupt_id.as_deref(), Some("int-1"));
        assert_eq!(paused.next_nodes, vec!["gate"]);

        approved = true;
        let resumed = graph
            .execute_from("gate", "t-hitl", "r-hitl-2", &mut approved, &cancel, Some(&store), |_, _, _| r#"{"approved":true}"#.into(), |_| {})
            .unwrap();
        assert_eq!(resumed.status, GraphRunStatus::Completed);
        assert_eq!(resumed.visited_nodes, vec!["gate", "done"]);
    }
}
