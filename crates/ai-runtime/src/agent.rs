//! Lightweight Agent Loop without LangGraph or `RunGate` write locks.
//!
//! Features:
//! - Streaming token emission via callback (`LlmClient` trait).
//! - Multi-turn `ToolRegistry` execution with bounded step budget.
//! - Human-in-the-Loop (HITL) suspend & resume without holding thread/run locks.
//! - Plaintext relational table persistence callback (`MessagePersistence` trait).

use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Role of a message in the conversation history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

impl Role {
    pub fn as_str(&self) -> &'static str {
        match self {
            Role::System => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => "tool",
        }
    }
}

/// A single chat message passed to/from the LLM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
    pub tool_call_id: Option<String>,
    pub tool_name: Option<String>,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: Role::System,
            content: content.into(),
            tool_call_id: None,
            tool_name: None,
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: content.into(),
            tool_call_id: None,
            tool_name: None,
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: Role::Assistant,
            content: content.into(),
            tool_call_id: None,
            tool_name: None,
        }
    }

    pub fn tool_result(
        tool_call_id: impl Into<String>,
        tool_name: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            role: Role::Tool,
            content: content.into(),
            tool_call_id: Some(tool_call_id.into()),
            tool_name: Some(tool_name.into()),
        }
    }
}

/// Metadata describing a tool exposed to the LLM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters_json_schema: String,
    pub requires_approval: bool,
}

/// A tool invocation requested by the LLM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCallRequest {
    pub call_id: String,
    pub name: String,
    pub arguments_json: String,
}

/// Token usage accounting reported by the LLM backend.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TokenUsage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
}

impl TokenUsage {
    pub fn accumulate(&mut self, other: TokenUsage) {
        self.prompt_tokens = self.prompt_tokens.saturating_add(other.prompt_tokens);
        self.completion_tokens = self
            .completion_tokens
            .saturating_add(other.completion_tokens);
    }
}

/// Streaming events emitted by an `LlmClient`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LlmEvent {
    Token(String),
    ToolCall(ToolCallRequest),
    Usage(TokenUsage),
    Done,
}

/// Request sent to an `LlmClient` implementation (e.g., OpenAI-compatible HTTP/SSE adapter).
#[derive(Debug, Clone)]
pub struct LlmRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<ToolSpec>,
    pub temperature_tenths: u8,
    pub max_tokens: Option<u32>,
}

/// Error returned by the Agent Loop, LLM client, tools, or persistence layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentError {
    LlmTransport(String),
    ToolNotFound(String),
    ToolExecution { tool: String, message: String },
    Persistence(String),
    MaxStepsExceeded(usize),
    Cancelled,
    InvalidResumeState(String),
}

impl fmt::Display for AgentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AgentError::LlmTransport(msg) => write!(f, "LLM transport error: {}", msg),
            AgentError::ToolNotFound(name) => write!(f, "Tool not found: {}", name),
            AgentError::ToolExecution { tool, message } => {
                write!(f, "Tool '{}' execution failed: {}", tool, message)
            }
            AgentError::Persistence(msg) => write!(f, "Persistence error: {}", msg),
            AgentError::MaxStepsExceeded(n) => {
                write!(f, "Agent loop exceeded maximum steps ({})", n)
            }
            AgentError::Cancelled => write!(f, "Agent execution cancelled"),
            AgentError::InvalidResumeState(msg) => {
                write!(f, "Invalid HITL resume state: {}", msg)
            }
        }
    }
}

impl Error for AgentError {}

/// Decoupled LLM HTTP/SSE streaming client trait.
pub trait LlmClient: Send + Sync {
    fn stream_completion(
        &self,
        request: &LlmRequest,
        cancel: Option<&Arc<AtomicBool>>,
        on_event: &mut dyn FnMut(LlmEvent),
    ) -> Result<(), AgentError>;
}

/// Runtime context passed into tool executions.
#[derive(Debug, Clone)]
pub struct ToolContext {
    pub session_id: String,
    pub turn_id: String,
    pub user_id: String,
}

/// Executable tool trait registered in `ToolRegistry`.
pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;
    fn execute(&self, ctx: &ToolContext, arguments_json: &str) -> Result<String, String>;
}

/// Registry managing available tools for the text Agent Loop.
#[derive(Default)]
pub struct ToolRegistry {
    tools: HashMap<String, Box<dyn Tool>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self {
            tools: HashMap::new(),
        }
    }

    pub fn register<T: Tool + 'static>(&mut self, tool: T) {
        let name = tool.spec().name;
        self.tools.insert(name, Box::new(tool));
    }

    pub fn get(&self, name: &str) -> Option<&dyn Tool> {
        self.tools.get(name).map(|b| b.as_ref())
    }

    pub fn specs(&self) -> Vec<ToolSpec> {
        let mut list: Vec<ToolSpec> = self.tools.values().map(|t| t.spec()).collect();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list
    }

    pub fn len(&self) -> usize {
        self.tools.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }
}

/// Plaintext relational message status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageStatus {
    Completed,
    PendingApproval,
    Rejected,
}

/// Plaintext relational table row emitted to `MessagePersistence`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaintextMessageRecord {
    pub message_id: String,
    pub session_id: String,
    pub turn_id: String,
    pub step: usize,
    pub role: Role,
    pub content: String,
    pub tool_name: Option<String>,
    pub tool_call_id: Option<String>,
    pub status: MessageStatus,
}

/// Snapshot persisted when HITL approval is required.
/// Holding no locks, the turn can be resumed later on any worker instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitlSuspension {
    pub suspension_id: String,
    pub session_id: String,
    pub turn_id: String,
    pub user_id: String,
    pub step: usize,
    pub pending_calls: Vec<ToolCallRequest>,
    pub history: Vec<ChatMessage>,
    pub accumulated_usage: TokenUsage,
}

/// Human decision submitted to resume a suspended turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HitlDecision {
    /// Approve all pending tool calls, optionally overriding arguments by `call_id`.
    Approved {
        edited_arguments: HashMap<String, String>,
    },
    /// Reject the pending tool calls with an explanation fed back to the LLM.
    Rejected { reason: String },
}

/// Callback trait for persisting plaintext messages and HITL checkpoints
/// directly into relational tables without any `RunGate` write lock.
pub trait MessagePersistence: Send + Sync {
    fn persist_message(&self, record: &PlaintextMessageRecord) -> Result<(), AgentError>;
    fn persist_suspension(&self, suspension: &HitlSuspension) -> Result<(), AgentError>;
}

/// No-op persistence adapter for stateless or benchmark invocations.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopPersistence;

impl MessagePersistence for NoopPersistence {
    fn persist_message(&self, _record: &PlaintextMessageRecord) -> Result<(), AgentError> {
        Ok(())
    }

    fn persist_suspension(&self, _suspension: &HitlSuspension) -> Result<(), AgentError> {
        Ok(())
    }
}

/// Configuration for `AgentLoop`.
#[derive(Debug, Clone)]
pub struct AgentConfig {
    pub model: String,
    pub max_steps: usize,
    pub temperature_tenths: u8,
    pub max_tokens: Option<u32>,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            model: String::from("default-chat-model"),
            max_steps: 8,
            temperature_tenths: 7,
            max_tokens: Some(2048),
        }
    }
}

/// Input for a single turn of the lightweight Agent Loop.
#[derive(Debug, Clone)]
pub struct AgentTurnInput {
    pub session_id: String,
    pub turn_id: String,
    pub user_id: String,
    pub system_prompt: String,
    pub history: Vec<ChatMessage>,
    pub user_message: String,
}

/// Final outcome of an Agent Loop execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentOutcome {
    Completed {
        final_response: String,
        steps_executed: usize,
        usage: TokenUsage,
        history: Vec<ChatMessage>,
    },
    Suspended(HitlSuspension),
}

/// Lightweight, lock-free Agent Loop replacing LangGraph & `RunGate`.
pub struct AgentLoop<'a> {
    config: AgentConfig,
    llm: &'a dyn LlmClient,
    tools: &'a ToolRegistry,
    persistence: &'a dyn MessagePersistence,
}

impl<'a> AgentLoop<'a> {
    pub fn new(
        config: AgentConfig,
        llm: &'a dyn LlmClient,
        tools: &'a ToolRegistry,
        persistence: &'a dyn MessagePersistence,
    ) -> Self {
        Self {
            config,
            llm,
            tools,
            persistence,
        }
    }

    /// Runs a new user turn from start to completion or HITL suspension.
    pub fn run_turn(
        &self,
        input: AgentTurnInput,
        cancel: Option<&Arc<AtomicBool>>,
        on_token: &mut dyn FnMut(&str),
    ) -> Result<AgentOutcome, AgentError> {
        let mut messages = Vec::with_capacity(input.history.len() + 2);
        if !input.system_prompt.is_empty() {
            let has_system = input
                .history
                .first()
                .map(|m| m.role == Role::System)
                .unwrap_or(false);
            if !has_system {
                messages.push(ChatMessage::system(input.system_prompt));
            }
        }
        messages.extend(input.history);
        messages.push(ChatMessage::user(input.user_message.clone()));

        self.persistence.persist_message(&PlaintextMessageRecord {
            message_id: format!("{}:user", input.turn_id),
            session_id: input.session_id.clone(),
            turn_id: input.turn_id.clone(),
            step: 0,
            role: Role::User,
            content: input.user_message,
            tool_name: None,
            tool_call_id: None,
            status: MessageStatus::Completed,
        })?;

        let ctx = ToolContext {
            session_id: input.session_id,
            turn_id: input.turn_id,
            user_id: input.user_id,
        };

        self.drive_loop(&ctx, messages, 0, TokenUsage::default(), cancel, on_token)
    }

    /// Resumes a previously suspended HITL turn after human approval or rejection.
    pub fn resume_hitl(
        &self,
        suspension: HitlSuspension,
        decision: HitlDecision,
        cancel: Option<&Arc<AtomicBool>>,
        on_token: &mut dyn FnMut(&str),
    ) -> Result<AgentOutcome, AgentError> {
        if suspension.pending_calls.is_empty() {
            return Err(AgentError::InvalidResumeState(String::from(
                "suspension has no pending tool calls",
            )));
        }

        let ctx = ToolContext {
            session_id: suspension.session_id,
            turn_id: suspension.turn_id,
            user_id: suspension.user_id,
        };
        let mut history = suspension.history;
        let step = suspension.step;

        match decision {
            HitlDecision::Approved { edited_arguments } => {
                for call in &suspension.pending_calls {
                    let args = edited_arguments
                        .get(&call.call_id)
                        .map(|s| s.as_str())
                        .unwrap_or(call.arguments_json.as_str());
                    let output = self.execute_single_tool(&ctx, &call.name, args)?;
                    history.push(ChatMessage::tool_result(
                        call.call_id.clone(),
                        call.name.clone(),
                        output.clone(),
                    ));
                    self.persistence.persist_message(&PlaintextMessageRecord {
                        message_id: format!("{}:step{}:tool:{}", ctx.turn_id, step, call.call_id),
                        session_id: ctx.session_id.clone(),
                        turn_id: ctx.turn_id.clone(),
                        step,
                        role: Role::Tool,
                        content: output,
                        tool_name: Some(call.name.clone()),
                        tool_call_id: Some(call.call_id.clone()),
                        status: MessageStatus::Completed,
                    })?;
                }
            }
            HitlDecision::Rejected { reason } => {
                for call in &suspension.pending_calls {
                    let rejection_msg = format!("Tool call rejected by user: {}", reason);
                    history.push(ChatMessage::tool_result(
                        call.call_id.clone(),
                        call.name.clone(),
                        rejection_msg.clone(),
                    ));
                    self.persistence.persist_message(&PlaintextMessageRecord {
                        message_id: format!(
                            "{}:step{}:tool_rejected:{}",
                            ctx.turn_id, step, call.call_id
                        ),
                        session_id: ctx.session_id.clone(),
                        turn_id: ctx.turn_id.clone(),
                        step,
                        role: Role::Tool,
                        content: rejection_msg,
                        tool_name: Some(call.name.clone()),
                        tool_call_id: Some(call.call_id.clone()),
                        status: MessageStatus::Rejected,
                    })?;
                }
            }
        }

        self.drive_loop(
            &ctx,
            history,
            step + 1,
            suspension.accumulated_usage,
            cancel,
            on_token,
        )
    }

    fn drive_loop(
        &self,
        ctx: &ToolContext,
        mut history: Vec<ChatMessage>,
        start_step: usize,
        mut total_usage: TokenUsage,
        cancel: Option<&Arc<AtomicBool>>,
        on_token: &mut dyn FnMut(&str),
    ) -> Result<AgentOutcome, AgentError> {
        let tool_specs = self.tools.specs();

        for step in start_step..self.config.max_steps {
            if is_cancelled(cancel) {
                return Err(AgentError::Cancelled);
            }

            let req = LlmRequest {
                model: self.config.model.clone(),
                messages: history.clone(),
                tools: tool_specs.clone(),
                temperature_tenths: self.config.temperature_tenths,
                max_tokens: self.config.max_tokens,
            };

            let mut assistant_buf = String::new();
            let mut requested_calls: Vec<ToolCallRequest> = Vec::new();
            let mut step_usage = TokenUsage::default();
            let mut cancelled_mid_stream = false;

            self.llm.stream_completion(&req, cancel, &mut |ev| {
                if is_cancelled(cancel) {
                    cancelled_mid_stream = true;
                    return;
                }
                match ev {
                    LlmEvent::Token(tok) => {
                        on_token(&tok);
                        assistant_buf.push_str(&tok);
                    }
                    LlmEvent::ToolCall(call) => {
                        requested_calls.push(call);
                    }
                    LlmEvent::Usage(u) => {
                        step_usage.accumulate(u);
                    }
                    LlmEvent::Done => {}
                }
            })?;

            if cancelled_mid_stream || is_cancelled(cancel) {
                return Err(AgentError::Cancelled);
            }

            total_usage.accumulate(step_usage);

            if requested_calls.is_empty() {
                history.push(ChatMessage::assistant(assistant_buf.clone()));
                self.persistence.persist_message(&PlaintextMessageRecord {
                    message_id: format!("{}:step{}:assistant", ctx.turn_id, step),
                    session_id: ctx.session_id.clone(),
                    turn_id: ctx.turn_id.clone(),
                    step,
                    role: Role::Assistant,
                    content: assistant_buf.clone(),
                    tool_name: None,
                    tool_call_id: None,
                    status: MessageStatus::Completed,
                })?;

                return Ok(AgentOutcome::Completed {
                    final_response: assistant_buf,
                    steps_executed: step + 1,
                    usage: total_usage,
                    history,
                });
            }

            if !assistant_buf.is_empty() {
                history.push(ChatMessage::assistant(assistant_buf.clone()));
                self.persistence.persist_message(&PlaintextMessageRecord {
                    message_id: format!("{}:step{}:assistant_thought", ctx.turn_id, step),
                    session_id: ctx.session_id.clone(),
                    turn_id: ctx.turn_id.clone(),
                    step,
                    role: Role::Assistant,
                    content: assistant_buf,
                    tool_name: None,
                    tool_call_id: None,
                    status: MessageStatus::PendingApproval,
                })?;
            }

            // Check whether any requested tool requires HITL approval.
            let mut needs_hitl = false;
            for call in &requested_calls {
                let tool = self
                    .tools
                    .get(&call.name)
                    .ok_or_else(|| AgentError::ToolNotFound(call.name.clone()))?;
                if tool.spec().requires_approval {
                    needs_hitl = true;
                    break;
                }
            }

            if needs_hitl {
                let suspension = HitlSuspension {
                    suspension_id: format!("{}:hitl:step{}", ctx.turn_id, step),
                    session_id: ctx.session_id.clone(),
                    turn_id: ctx.turn_id.clone(),
                    user_id: ctx.user_id.clone(),
                    step,
                    pending_calls: requested_calls,
                    history,
                    accumulated_usage: total_usage,
                };
                self.persistence.persist_suspension(&suspension)?;
                return Ok(AgentOutcome::Suspended(suspension));
            }

            // Execute non-HITL tool calls immediately and continue loop.
            for call in &requested_calls {
                if is_cancelled(cancel) {
                    return Err(AgentError::Cancelled);
                }
                let output = self.execute_single_tool(ctx, &call.name, &call.arguments_json)?;
                history.push(ChatMessage::tool_result(
                    call.call_id.clone(),
                    call.name.clone(),
                    output.clone(),
                ));
                self.persistence.persist_message(&PlaintextMessageRecord {
                    message_id: format!("{}:step{}:tool:{}", ctx.turn_id, step, call.call_id),
                    session_id: ctx.session_id.clone(),
                    turn_id: ctx.turn_id.clone(),
                    step,
                    role: Role::Tool,
                    content: output,
                    tool_name: Some(call.name.clone()),
                    tool_call_id: Some(call.call_id.clone()),
                    status: MessageStatus::Completed,
                })?;
            }
        }

        Err(AgentError::MaxStepsExceeded(self.config.max_steps))
    }

    fn execute_single_tool(
        &self,
        ctx: &ToolContext,
        tool_name: &str,
        arguments_json: &str,
    ) -> Result<String, AgentError> {
        let tool = self
            .tools
            .get(tool_name)
            .ok_or_else(|| AgentError::ToolNotFound(tool_name.to_string()))?;
        tool.execute(ctx, arguments_json)
            .map_err(|message| AgentError::ToolExecution {
                tool: tool_name.to_string(),
                message,
            })
    }
}

fn is_cancelled(cancel: Option<&Arc<AtomicBool>>) -> bool {
    match cancel {
        Some(flag) => flag.load(Ordering::Acquire),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct ScriptedLlm {
        turns: Mutex<Vec<Vec<LlmEvent>>>,
    }

    impl ScriptedLlm {
        fn new(turns: Vec<Vec<LlmEvent>>) -> Self {
            Self {
                turns: Mutex::new(turns),
            }
        }
    }

    impl LlmClient for ScriptedLlm {
        fn stream_completion(
            &self,
            _request: &LlmRequest,
            cancel: Option<&Arc<AtomicBool>>,
            on_event: &mut dyn FnMut(LlmEvent),
        ) -> Result<(), AgentError> {
            let events = {
                let mut guard = self.turns.lock().unwrap();
                if guard.is_empty() {
                    return Err(AgentError::LlmTransport(String::from("no scripted turns")));
                }
                guard.remove(0)
            };
            for ev in events {
                if is_cancelled(cancel) {
                    return Err(AgentError::Cancelled);
                }
                on_event(ev);
            }
            Ok(())
        }
    }

    struct MemoryPersistence {
        messages: Mutex<Vec<PlaintextMessageRecord>>,
        suspensions: Mutex<Vec<HitlSuspension>>,
    }

    impl MemoryPersistence {
        fn new() -> Self {
            Self {
                messages: Mutex::new(Vec::new()),
                suspensions: Mutex::new(Vec::new()),
            }
        }
    }

    impl MessagePersistence for MemoryPersistence {
        fn persist_message(&self, record: &PlaintextMessageRecord) -> Result<(), AgentError> {
            self.messages.lock().unwrap().push(record.clone());
            Ok(())
        }

        fn persist_suspension(&self, suspension: &HitlSuspension) -> Result<(), AgentError> {
            self.suspensions.lock().unwrap().push(suspension.clone());
            Ok(())
        }
    }

    struct EchoTool {
        requires_approval: bool,
    }

    impl Tool for EchoTool {
        fn spec(&self) -> ToolSpec {
            ToolSpec {
                name: String::from("echo"),
                description: String::from("Echoes arguments"),
                parameters_json_schema: String::from(r#"{"type":"object"}"#),
                requires_approval: self.requires_approval,
            }
        }

        fn execute(&self, _ctx: &ToolContext, arguments_json: &str) -> Result<String, String> {
            Ok(format!("echo:{}", arguments_json))
        }
    }

    #[test]
    fn streams_tokens_and_persists_plaintext_messages() {
        let llm = ScriptedLlm::new(vec![vec![
            LlmEvent::Token(String::from("Hello ")),
            LlmEvent::Token(String::from("world!")),
            LlmEvent::Usage(TokenUsage {
                prompt_tokens: 10,
                completion_tokens: 2,
            }),
            LlmEvent::Done,
        ]]);
        let tools = ToolRegistry::new();
        let store = MemoryPersistence::new();
        let agent = AgentLoop::new(AgentConfig::default(), &llm, &tools, &store);

        let mut streamed = Vec::new();
        let outcome = agent
            .run_turn(
                AgentTurnInput {
                    session_id: String::from("s1"),
                    turn_id: String::from("t1"),
                    user_id: String::from("u1"),
                    system_prompt: String::from("You are helpful."),
                    history: vec![],
                    user_message: String::from("Hi"),
                },
                None,
                &mut |tok| streamed.push(tok.to_string()),
            )
            .unwrap();

        assert_eq!(streamed, vec!["Hello ", "world!"]);
        match outcome {
            AgentOutcome::Completed {
                final_response,
                steps_executed,
                usage,
                ..
            } => {
                assert_eq!(final_response, "Hello world!");
                assert_eq!(steps_executed, 1);
                assert_eq!(usage.prompt_tokens, 10);
                assert_eq!(usage.completion_tokens, 2);
            }
            other => panic!("unexpected outcome: {:?}", other),
        }

        let persisted = store.messages.lock().unwrap();
        assert_eq!(persisted.len(), 2);
        assert_eq!(persisted[0].role, Role::User);
        assert_eq!(persisted[0].content, "Hi");
        assert_eq!(persisted[1].role, Role::Assistant);
        assert_eq!(persisted[1].content, "Hello world!");
    }

    #[test]
    fn executes_multi_turn_tool_calls_without_locks() {
        let llm = ScriptedLlm::new(vec![
            vec![
                LlmEvent::ToolCall(ToolCallRequest {
                    call_id: String::from("c1"),
                    name: String::from("echo"),
                    arguments_json: String::from(r#"{"msg":"ping"}"#),
                }),
                LlmEvent::Usage(TokenUsage {
                    prompt_tokens: 12,
                    completion_tokens: 5,
                }),
                LlmEvent::Done,
            ],
            vec![
                LlmEvent::Token(String::from("Done: ping")),
                LlmEvent::Usage(TokenUsage {
                    prompt_tokens: 20,
                    completion_tokens: 3,
                }),
                LlmEvent::Done,
            ],
        ]);

        let mut tools = ToolRegistry::new();
        tools.register(EchoTool {
            requires_approval: false,
        });
        let store = MemoryPersistence::new();
        let agent = AgentLoop::new(AgentConfig::default(), &llm, &tools, &store);

        let mut streamed = String::new();
        let outcome = agent
            .run_turn(
                AgentTurnInput {
                    session_id: String::from("s1"),
                    turn_id: String::from("t2"),
                    user_id: String::from("u1"),
                    system_prompt: String::new(),
                    history: vec![],
                    user_message: String::from("Ping"),
                },
                None,
                &mut |tok| streamed.push_str(tok),
            )
            .unwrap();

        match outcome {
            AgentOutcome::Completed {
                final_response,
                steps_executed,
                usage,
                ..
            } => {
                assert_eq!(final_response, "Done: ping");
                assert_eq!(streamed, "Done: ping");
                assert_eq!(steps_executed, 2);
                assert_eq!(usage.prompt_tokens, 32);
                assert_eq!(usage.completion_tokens, 8);
            }
            other => panic!("unexpected outcome: {:?}", other),
        }

        let persisted = store.messages.lock().unwrap();
        assert_eq!(persisted.len(), 3);
        assert_eq!(persisted[1].role, Role::Tool);
        assert_eq!(persisted[1].content, r#"echo:{"msg":"ping"}"#);
    }

    #[test]
    fn hitl_suspends_and_resumes_on_approval_and_rejection() {
        let llm = ScriptedLlm::new(vec![
            vec![
                LlmEvent::ToolCall(ToolCallRequest {
                    call_id: String::from("c_hitl"),
                    name: String::from("echo"),
                    arguments_json: String::from(r#"{"amount":100}"#),
                }),
                LlmEvent::Done,
            ],
            vec![
                LlmEvent::Token(String::from("Approved result applied.")),
                LlmEvent::Done,
            ],
        ]);
        let mut tools = ToolRegistry::new();
        tools.register(EchoTool {
            requires_approval: true,
        });
        let store = MemoryPersistence::new();
        let agent = AgentLoop::new(AgentConfig::default(), &llm, &tools, &store);

        let first = agent
            .run_turn(
                AgentTurnInput {
                    session_id: String::from("s2"),
                    turn_id: String::from("t3"),
                    user_id: String::from("u1"),
                    system_prompt: String::new(),
                    history: vec![],
                    user_message: String::from("Transfer 100"),
                },
                None,
                &mut |_| {},
            )
            .unwrap();

        let suspension = match first {
            AgentOutcome::Suspended(s) => s,
            other => panic!("expected suspension, got {:?}", other),
        };
        assert_eq!(store.suspensions.lock().unwrap().len(), 1);
        assert_eq!(suspension.pending_calls.len(), 1);

        let mut edited = HashMap::new();
        edited.insert(String::from("c_hitl"), String::from(r#"{"amount":50}"#));
        let resumed = agent
            .resume_hitl(
                suspension.clone(),
                HitlDecision::Approved {
                    edited_arguments: edited,
                },
                None,
                &mut |_| {},
            )
            .unwrap();

        match resumed {
            AgentOutcome::Completed {
                final_response,
                history,
                ..
            } => {
                assert_eq!(final_response, "Approved result applied.");
                assert!(history
                    .iter()
                    .any(|m| m.role == Role::Tool && m.content == r#"echo:{"amount":50}"#));
            }
            other => panic!("expected completion, got {:?}", other),
        }

        // Also verify rejection path.
        let llm_reject = ScriptedLlm::new(vec![vec![
            LlmEvent::Token(String::from("Understood, cancelled.")),
            LlmEvent::Done,
        ]]);
        let agent_reject = AgentLoop::new(AgentConfig::default(), &llm_reject, &tools, &store);
        let rejected = agent_reject
            .resume_hitl(
                suspension,
                HitlDecision::Rejected {
                    reason: String::from("too expensive"),
                },
                None,
                &mut |_| {},
            )
            .unwrap();
        match rejected {
            AgentOutcome::Completed {
                final_response,
                history,
                ..
            } => {
                assert_eq!(final_response, "Understood, cancelled.");
                assert!(history
                    .iter()
                    .any(|m| m.role == Role::Tool && m.content.contains("too expensive")));
            }
            other => panic!("expected completion after rejection, got {:?}", other),
        }
    }

    #[test]
    fn cancellation_stops_execution_immediately() {
        let llm = ScriptedLlm::new(vec![vec![
            LlmEvent::Token(String::from("part1")),
            LlmEvent::Token(String::from("part2")),
        ]]);
        let tools = ToolRegistry::new();
        let store = NoopPersistence;
        let agent = AgentLoop::new(AgentConfig::default(), &llm, &tools, &store);

        let cancel = Arc::new(AtomicBool::new(true));
        let res = agent.run_turn(
            AgentTurnInput {
                session_id: String::from("s3"),
                turn_id: String::from("t4"),
                user_id: String::from("u1"),
                system_prompt: String::new(),
                history: vec![],
                user_message: String::from("Stop"),
            },
            Some(&cancel),
            &mut |_| {},
        );
        assert_eq!(res, Err(AgentError::Cancelled));
    }

    #[test]
    fn enforces_max_steps_and_rejects_unknown_tools() {
        let llm_unknown = ScriptedLlm::new(vec![vec![
            LlmEvent::ToolCall(ToolCallRequest {
                call_id: String::from("c_missing"),
                name: String::from("nonexistent"),
                arguments_json: String::from("{}"),
            }),
            LlmEvent::Done,
        ]]);
        let tools = ToolRegistry::new();
        let agent = AgentLoop::new(AgentConfig::default(), &llm_unknown, &tools, &NoopPersistence);
        let err = agent
            .run_turn(
                AgentTurnInput {
                    session_id: String::from("s4"),
                    turn_id: String::from("t5"),
                    user_id: String::from("u1"),
                    system_prompt: String::new(),
                    history: vec![],
                    user_message: String::from("Call unknown"),
                },
                None,
                &mut |_| {},
            )
            .unwrap_err();
        assert_eq!(err, AgentError::ToolNotFound(String::from("nonexistent")));

        let llm_loop = ScriptedLlm::new(vec![
            vec![
                LlmEvent::ToolCall(ToolCallRequest {
                    call_id: String::from("c1"),
                    name: String::from("echo"),
                    arguments_json: String::from("{}"),
                }),
                LlmEvent::Done,
            ],
            vec![
                LlmEvent::ToolCall(ToolCallRequest {
                    call_id: String::from("c2"),
                    name: String::from("echo"),
                    arguments_json: String::from("{}"),
                }),
                LlmEvent::Done,
            ],
        ]);
        let mut reg = ToolRegistry::new();
        reg.register(EchoTool {
            requires_approval: false,
        });
        let cfg = AgentConfig {
            max_steps: 2,
            ..AgentConfig::default()
        };
        let agent2 = AgentLoop::new(cfg, &llm_loop, &reg, &NoopPersistence);
        let err2 = agent2
            .run_turn(
                AgentTurnInput {
                    session_id: String::from("s4"),
                    turn_id: String::from("t6"),
                    user_id: String::from("u1"),
                    system_prompt: String::new(),
                    history: vec![],
                    user_message: String::from("Loop"),
                },
                None,
                &mut |_| {},
            )
            .unwrap_err();
        assert_eq!(err2, AgentError::MaxStepsExceeded(2));
    }
}
