//! Built-in turn routing state machine (`router -> voice_fast | chitchat | rag | normal`).

use super::*;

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

