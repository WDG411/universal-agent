//! Conversation, message, and live LLM SSE streaming handlers for [`GatewayApp`].

use std::io::Write;
use std::net::TcpStream;

use crate::auth::{AuthPrincipal, AuthService, Role};
use crate::conversations::{ComplianceStatus, ConversationError};
use crate::http::{format_unix_iso, GatewayApp, HttpRequest, HttpResponse};
use crate::http_server::write_http_chunk;
use crate::json::{json_opt_string, json_string, parse_json};
use crate::modules::llm_stream::{
    stream_chat_completion_incremental, LlmStreamEvent, StreamChatMessage, StreamChatRequest,
};
use crate::modules::models_ext;

/// Controls whether turn preparation persists a user message or runs as a side-effect-free warmup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TurnPersistMode {
    /// Validate content, persist the user message, and trim real conversation history.
    PersistUserMessage,
    /// Side-effect-free warmup: do not persist any message, append synthetic `"hi"`, and cap
    /// completion at `max_tokens = Some(1)` with `include_usage = false`.
    DryRunWarmup,
}

/// Named context for preparing a chat or voice LLM turn.
pub(crate) struct TurnPrepareContext<'a> {
    pub conv_id: &'a str,
    pub persist_mode: TurnPersistMode,
    pub force_voice_mode: bool,
}

/// Named result of preparing a chat or voice turn (replaces legacy 8-tuple).
pub(crate) struct PreparedChatTurn {
    pub principal: AuthPrincipal,
    pub chosen_model_id: String,
    pub user_msg_id: Option<String>,
    pub user_text: String,
    pub is_first_turn: bool,
    pub stream_req: StreamChatRequest,
    pub turn_state: ai_runtime::graph::TurnGraphState,
    pub visited_nodes: Vec<String>,
}

impl GatewayApp {
    pub(crate) fn conversation_dto_json(c: &crate::conversations::Conversation) -> String {
        let pinned = c.pinned_at.is_some();
        let pinned_at_iso = c.pinned_at.map(format_unix_iso);
        let updated_iso = format_unix_iso(c.updated_at);
        let created_iso = format_unix_iso(c.created_at);
        format!(
            r#"{{"id":{},"thread_id":{},"title":{},"model_id":{},"pinned":{},"is_pinned":{},"pinned_at":{},"compliance_status":{},"compliance_version":{},"updated_at":{},"created_at":{}}}"#,
            json_string(&c.id),
            json_string(&c.id),
            json_string(&c.title),
            json_string(&c.model_id),
            pinned,
            pinned,
            json_opt_string(pinned_at_iso.as_deref()),
            json_string(c.compliance_status.as_str()),
            c.compliance_version,
            json_string(&updated_iso),
            json_string(&created_iso),
        )
    }

    pub(crate) fn handle_list_conversations(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let items = self.conversations.list_conversations(&principal.user_id);
        let serialized: Vec<String> = items.iter().map(Self::conversation_dto_json).collect();
        HttpResponse::json(200, format!("[{}]", serialized.join(",")))
    }

    pub(crate) fn handle_android_chat_thread_list(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let items = self.conversations.list_conversations(&principal.user_id);
        let serialized: Vec<String> = items.iter().map(Self::conversation_dto_json).collect();
        HttpResponse::json(200, format!(r#"{{"threads":[{}]}}"#, serialized.join(",")))
    }

    pub(crate) fn handle_create_conversation(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let title = json.get_str("title").unwrap_or("新对话");
        let model_id = json.get_str("model_id").unwrap_or("deepseek-v3-chat");
        let c = self
            .conversations
            .create_conversation(&principal.user_id, title, model_id, None);
        HttpResponse::json(201, Self::conversation_dto_json(&c))
    }



    pub(crate) fn handle_update_compliance(&self, req: &HttpRequest, conv_id: &str) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if AuthService::require_role(&principal, Role::Admin).is_err() {
            return HttpResponse::error(403, "FORBIDDEN", "admin role required");
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let status = match json
            .get_str("compliance_status")
            .and_then(ComplianceStatus::parse)
        {
            Some(s) => s,
            None => return HttpResponse::error(400, "INVALID_STATUS", "invalid compliance_status"),
        };
        let expected = json.get_str("expected").and_then(ComplianceStatus::parse);
        let reason = json.get_str("reason").map(|s| s.to_string());

        match self
            .conversations
            .update_compliance_status(conv_id, expected, status, reason)
        {
            Ok(c) => HttpResponse::json(
                200,
                format!(
                    r#"{{"id":{},"compliance_status":{},"compliance_version":{}}}"#,
                    json_string(&c.id),
                    json_string(c.compliance_status.as_str()),
                    c.compliance_version
                ),
            ),
            Err(ConversationError::ComplianceCasConflict { .. }) => {
                HttpResponse::error(409, "COMPLIANCE_CAS_CONFLICT", "concurrent status update")
            }
            Err(e) => HttpResponse::error(404, "NOT_FOUND", &e.to_string()),
        }
    }

    pub(crate) fn handle_delete_conversation(&self, req: &HttpRequest, conv_id: &str) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let is_admin = principal.role == Role::Admin;
        match self
            .conversations
            .delete_conversation(conv_id, &principal.user_id, is_admin)
        {
            Ok(()) => HttpResponse::json(200, r#"{"deleted":true}"#.to_string()),
            Err(ConversationError::Forbidden) => {
                HttpResponse::error(403, "FORBIDDEN", "not conversation owner")
            }
            Err(e) => HttpResponse::error(404, "NOT_FOUND", &e.to_string()),
        }
    }

    pub(crate) fn handle_list_messages(&self, req: &HttpRequest, conv_id: &str) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let is_admin = principal.role == Role::Admin;
        if let Err(e) =
            self.conversations
                .get_conversation_for_user(conv_id, &principal.user_id, is_admin)
        {
            let code = if matches!(e, ConversationError::Forbidden) {
                403
            } else {
                404
            };
            return HttpResponse::error(code, "CONVERSATION_ACCESS_ERROR", &e.to_string());
        }
        let msgs: Vec<String> = self
            .conversations
            .get_messages(conv_id)
            .iter()
            .map(|m| {
                format!(
                    r#"{{"id":{},"conversation_id":{},"role":{},"content":{},"created_at":{}}}"#,
                    json_string(&m.id),
                    json_string(&m.conversation_id),
                    json_string(&m.role),
                    json_string(&m.content),
                    json_string(&format_unix_iso(m.created_at))
                )
            })
            .collect();
        HttpResponse::json(200, format!("[{}]", msgs.join(",")))
    }

    pub(crate) fn handle_android_chat_thread_pin(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let conv_id = json
            .get_str("thread_id")
            .or_else(|| json.get_str("id"))
            .unwrap_or("");
        self.handle_patch_conversation(req, conv_id)
    }

    pub(crate) fn handle_android_chat_thread_delete(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let conv_id = json
            .get_str("thread_id")
            .or_else(|| json.get_str("id"))
            .unwrap_or("");
        self.handle_delete_conversation(req, conv_id)
    }

    pub(crate) fn handle_android_chat_thread_messages(&self, req: &HttpRequest) -> HttpResponse {
        let conv_id = req
            .path
            .split_once('?')
            .and_then(|(_, q)| {
                q.split('&')
                    .find_map(|kv| kv.strip_prefix("thread_id="))
            })
            .unwrap_or("");
        self.handle_list_messages(req, conv_id)
    }

    pub(crate) fn prepare_chat_stream_turn(
        &self,
        req: &HttpRequest,
        conv_id: &str,
    ) -> Result<PreparedChatTurn, HttpResponse> {
        let json = parse_json(&req.body)
            .map_err(|e| HttpResponse::error(400, "INVALID_JSON", &e.to_string()))?;
        self.prepare_chat_turn_from_json(
            req,
            &json,
            TurnPrepareContext {
                conv_id,
                persist_mode: TurnPersistMode::PersistUserMessage,
                force_voice_mode: false,
            },
        )
    }

    pub(crate) fn prepare_chat_turn_from_json(
        &self,
        req: &HttpRequest,
        json: &crate::json::JsonValue,
        ctx: TurnPrepareContext<'_>,
    ) -> Result<PreparedChatTurn, HttpResponse> {
        let principal = self.authenticate(req)?;
        let is_admin = principal.role == Role::Admin;
        let check_conv = match ctx.persist_mode {
            TurnPersistMode::PersistUserMessage => true,
            TurnPersistMode::DryRunWarmup => !ctx.conv_id.is_empty(),
        };
        if check_conv {
            if let Err(e) = self.conversations.get_conversation_for_user(
                ctx.conv_id,
                &principal.user_id,
                is_admin,
            ) {
                let code = if matches!(e, ConversationError::Forbidden) {
                    403
                } else {
                    404
                };
                return Err(HttpResponse::error(
                    code,
                    "CONVERSATION_ACCESS_ERROR",
                    &e.to_string(),
                ));
            }
        }

        let content = match ctx.persist_mode {
            TurnPersistMode::PersistUserMessage => {
                let text = json
                    .get_str("content")
                    .or_else(|| json.get_str("message"))
                    .unwrap_or("")
                    .trim();
                if text.is_empty() {
                    return Err(HttpResponse::error(
                        400,
                        "EMPTY_CONTENT",
                        "消息内容不能为空",
                    ));
                }
                text
            }
            TurnPersistMode::DryRunWarmup => "hi",
        };

        let requested_model = json
            .get_str("model_id")
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                json.get("models").and_then(|m| {
                    m.get_str("normal")
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| m.get_str("chat").filter(|s| !s.trim().is_empty()))
                        .or_else(|| m.get_str("chitchat").filter(|s| !s.trim().is_empty()))
                        .or_else(|| m.get_str("router").filter(|s| !s.trim().is_empty()))
                })
            });

        let voice_mode = ctx.force_voice_mode || json.get_bool("voice_mode").unwrap_or(false);
        let custom_system_prompt = json.get_str("system_prompt");
        let kb_count = json
            .get("kb_ids")
            .and_then(|v| v.as_array())
            .map(|a| a.len())
            .unwrap_or(0);
        let bindings = self
            .model_catalog
            .list_role_bindings(&principal.user_id)
            .unwrap_or_default();
        let chitchat_model_id = bindings
            .iter()
            .find(|b| b.role == "chitchat")
            .map(|b| b.model_id.clone());

        let mut turn_state = ai_runtime::graph::TurnGraphState::new(
            content,
            voice_mode,
            kb_count,
            requested_model.is_some(),
            chitchat_model_id.is_some(),
        );
        let routing_graph = ai_runtime::graph::build_turn_routing_graph();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let graph_thread_id = if ctx.conv_id.is_empty() {
            "warmup"
        } else {
            ctx.conv_id
        };
        let routing_outcome = routing_graph
            .execute(
                graph_thread_id,
                "routing",
                &mut turn_state,
                &cancel,
                None,
                |s, visited, status| s.to_values_json(visited, status),
                |_| {},
            )
            .map_err(|e| HttpResponse::error(500, "GRAPH_ERROR", &e.to_string()))?;

        let effective_requested = requested_model.or_else(|| {
            if turn_state.preferred_role == "chitchat" {
                chitchat_model_id.as_deref()
            } else {
                None
            }
        });

        // Resolve user's real configured model & platform API key (ZERO fake models)
        let (chosen_model, target) = self
            .model_catalog
            .resolve_chat_target(&principal.user_id, effective_requested)
            .map_err(|msg| HttpResponse::error(400, "NO_MODEL_CONFIGURED", &msg))?;

        let (user_msg_id, raw_messages, is_first_turn) = match ctx.persist_mode {
            TurnPersistMode::PersistUserMessage => {
                let user_msg = self
                    .conversations
                    .add_message(ctx.conv_id, "user", content)
                    .map_err(|e| HttpResponse::error(500, "MESSAGE_ERROR", &e.to_string()))?;
                let raw = self.conversations.get_messages(ctx.conv_id);
                let first = raw.len() <= 2;
                (Some(user_msg.id), raw, first)
            }
            TurnPersistMode::DryRunWarmup => {
                let raw = if ctx.conv_id.is_empty() {
                    Vec::new()
                } else {
                    self.conversations.get_messages(ctx.conv_id)
                };
                (None, raw, false)
            }
        };

        // Layered system/voice prompt injection + context window budget trimming
        let mut ctx_messages: Vec<ai_runtime::context::ContextMessage> =
            Vec::with_capacity(raw_messages.len() + 2);
        let has_leading_system = raw_messages
            .first()
            .map(|m| m.role == "system")
            .unwrap_or(false);
        if !has_leading_system {
            let sys_prompt =
                ai_runtime::context::build_system_prompt(voice_mode, custom_system_prompt);
            ctx_messages.push(ai_runtime::context::ContextMessage::new("system", sys_prompt));
        }
        for m in raw_messages {
            ctx_messages.push(ai_runtime::context::ContextMessage::new(m.role, m.content));
        }
        if matches!(ctx.persist_mode, TurnPersistMode::DryRunWarmup) {
            ctx_messages.push(ai_runtime::context::ContextMessage::new("user", content));
        }
        let budget = if voice_mode {
            ai_runtime::context::HistoryBudget::voice()
        } else {
            ai_runtime::context::HistoryBudget::text()
        };
        let history: Vec<StreamChatMessage> =
            ai_runtime::context::trim_history_by_budget(&ctx_messages, budget)
                .into_iter()
                .map(|m| StreamChatMessage::new(m.role, m.content))
                .collect();

        let effective_disable_thinking =
            chosen_model.disable_thinking || turn_state.force_disable_thinking;
        turn_state.model_id = Some(chosen_model.id.clone());
        turn_state.upstream_model = Some(chosen_model.upstream_name.clone());
        turn_state.effective_disable_thinking = effective_disable_thinking;
        turn_state.message_count = history.len();

        let mut stream_req =
            StreamChatRequest::from_target(&target, history, effective_disable_thinking);
        if matches!(ctx.persist_mode, TurnPersistMode::DryRunWarmup) {
            stream_req.max_tokens = Some(1);
            stream_req.include_usage = false;
        }
        Ok(PreparedChatTurn {
            principal,
            chosen_model_id: chosen_model.id,
            user_msg_id,
            user_text: content.to_string(),
            is_first_turn,
            stream_req,
            turn_state,
            visited_nodes: routing_outcome.visited_nodes,
        })
    }

    /// Spawns a detached background thread on the first turn to auto-generate a short Chinese
    /// conversation title (`WHERE title_source = 'default'`, never overwriting user-renamed threads).
    pub(crate) fn maybe_spawn_auto_title(
        &self,
        user_id: &str,
        conv_id: &str,
        user_text: &str,
        assistant_text: &str,
        base_req: &StreamChatRequest,
    ) {
        let pg = match self.pg.clone() {
            Some(p) => p,
            None => return,
        };
        let uid = match user_id.parse::<i64>() {
            Ok(u) => u,
            Err(_) => return,
        };
        if user_text.trim().is_empty() || assistant_text.trim().is_empty() {
            return;
        }
        let title_messages: Vec<StreamChatMessage> =
            ai_runtime::context::build_auto_title_messages(user_text, assistant_text)
                .into_iter()
                .map(|m| StreamChatMessage::new(m.role, m.content))
                .collect();
        let mut title_req = base_req.clone();
        title_req.messages = title_messages;
        title_req.disable_thinking = true;
        title_req.max_tokens = Some(32);
        title_req.tools_json = None;
        title_req.include_usage = false;
        title_req.timeout_secs = 20;

        let conv_id_owned = conv_id.to_string();
        let _ = std::thread::Builder::new()
            .name("auto-title".to_string())
            .spawn(move || {
                if let Ok(summary) = stream_chat_completion_incremental(&title_req, |_| true) {
                    if let Some(title) =
                        ai_runtime::context::sanitize_generated_title(&summary.content)
                    {
                        let _ = crate::modules::conversations_pg::PgConversationExt::apply_auto_title(
                            &pg,
                            uid,
                            &conv_id_owned,
                            &title,
                        );
                    }
                }
            });
    }

    pub(crate) fn format_sse_state_update(
        seq: usize,
        run_id: &str,
        next_nodes: &[&str],
        values_json: &str,
    ) -> String {
        let mut nodes_json = String::from("[");
        for (i, n) in next_nodes.iter().enumerate() {
            if i > 0 {
                nodes_json.push(',');
            }
            nodes_json.push_str(&json_string(n));
        }
        nodes_json.push(']');
        format!(
            "id: {}-0\nevent: state_update\ndata: {{\"run_id\":{},\"next_nodes\":{},\"values\":{}}}\n\n",
            seq,
            json_string(run_id),
            nodes_json,
            values_json,
        )
    }

    pub(crate) fn save_turn_checkpoint(
        &self,
        thread_id: &str,
        run_id: &str,
        step_tag: &str,
        status: ai_runtime::graph::GraphRunStatus,
        current_node: &str,
        next_nodes: Vec<String>,
        visited_nodes: &[String],
        values_json: String,
    ) {
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        ai_runtime::graph::GraphCheckpointStore::save_snapshot(
            self.graph_checkpoints.as_ref(),
            ai_runtime::graph::ThreadGraphSnapshot {
                thread_id: thread_id.to_string(),
                run_id: run_id.to_string(),
                checkpoint_id: format!("ckpt_{}_{}", run_id, step_tag),
                status,
                current_node: current_node.to_string(),
                next_nodes,
                visited_nodes: visited_nodes.to_vec(),
                values_json,
                updated_at_epoch: now_secs,
            },
        );
    }

    pub(crate) fn record_chat_quota_if_needed(&self, user_id: &str, model_id: &str, total_tokens: u64) {
        if let Some(ref pg) = self.pg {
            if total_tokens > 0 {
                let _ = models_ext::record_model_quota_usage(pg, user_id, model_id, total_tokens);
            }
        }
    }

    pub(crate) fn format_sse_run_started(run_id: &str, message_id: &str) -> String {
        format!(
            "id: 1-0\nevent: run_started\ndata: {{\"type\":\"run_started\",\"run_id\":{},\"message_id\":{}}}\n\n",
            json_string(run_id),
            json_string(message_id),
        )
    }

    pub(crate) fn format_sse_delta(seq: usize, ev_type: &str, message_id: &str, text: &str) -> String {
        format!(
            "id: {}-0\nevent: {}\ndata: {{\"type\":{},\"message_id\":{},\"text\":{}}}\n\n",
            seq,
            ev_type,
            json_string(ev_type),
            json_string(message_id),
            json_string(text),
        )
    }

    pub(crate) fn format_sse_run_completed(
        seq: usize,
        run_id: &str,
        message_id: &str,
        finish_reason: &str,
        ttft_ms: Option<u64>,
        duration_ms: Option<u64>,
    ) -> String {
        let reason = if finish_reason.is_empty() {
            "stop"
        } else {
            finish_reason
        };
        let mut extra = String::new();
        if let Some(ttft) = ttft_ms {
            extra.push_str(&format!(",\"ttft_ms\":{}", ttft));
        }
        if let Some(dur) = duration_ms {
            extra.push_str(&format!(",\"duration_ms\":{}", dur));
        }
        format!(
            "id: {}-0\nevent: run_completed\ndata: {{\"type\":\"run_completed\",\"run_id\":{},\"message_id\":{},\"finish_reason\":{}{}}}\n\n",
            seq,
            json_string(run_id),
            json_string(message_id),
            json_string(reason),
            extra,
        )
    }

    pub(crate) fn handle_stream_message(&self, req: &HttpRequest, conv_id: &str) -> HttpResponse {
        let PreparedChatTurn {
            principal,
            chosen_model_id,
            user_text,
            is_first_turn,
            stream_req,
            mut turn_state,
            mut visited_nodes,
            ..
        } = match self.prepare_chat_stream_turn(req, conv_id) {
            Ok(v) => v,
            Err(resp) => return resp,
        };

        let started_at = std::time::Instant::now();
        let mut ttft_ms: Option<u64> = None;
        let mut events: Vec<(bool, String)> = Vec::new();
        let summary = match stream_chat_completion_incremental(&stream_req, |ev| {
            match ev {
                LlmStreamEvent::ReasoningDelta(r) => {
                    if ttft_ms.is_none() && !r.is_empty() {
                        ttft_ms = Some(started_at.elapsed().as_millis() as u64);
                    }
                    events.push((true, r));
                }
                LlmStreamEvent::ContentDelta(c) => {
                    if ttft_ms.is_none() && !c.is_empty() {
                        ttft_ms = Some(started_at.elapsed().as_millis() as u64);
                    }
                    events.push((false, c));
                }
                _ => {}
            }
            true
        }) {
            Ok(s) => s,
            Err(err) => return HttpResponse::error(502, "UPSTREAM_LLM_ERROR", &err),
        };
        let duration_ms = Some(started_at.elapsed().as_millis() as u64);

        self.record_chat_quota_if_needed(&principal.user_id, &chosen_model_id, summary.total_tokens);

        let assistant_msg = match self
            .conversations
            .add_message(conv_id, "assistant", &summary.content)
        {
            Ok(m) => m,
            Err(e) => return HttpResponse::error(500, "MESSAGE_ERROR", &e.to_string()),
        };
        if is_first_turn {
            self.maybe_spawn_auto_title(
                &principal.user_id,
                conv_id,
                &user_text,
                &summary.content,
                &stream_req,
            );
        }
        let run_id = format!("run_{}", assistant_msg.id);
        let start_values = turn_state.to_values_json(
            &visited_nodes,
            ai_runtime::graph::GraphRunStatus::Running,
        );
        let mut sse = Self::format_sse_run_started(&run_id, &assistant_msg.id);
        sse.push_str(&Self::format_sse_state_update(
            2,
            &run_id,
            &["llm_stream"],
            &start_values,
        ));
        for (idx, (is_reasoning, text)) in events.iter().enumerate() {
            let ev_type = if *is_reasoning { "reasoning" } else { "delta" };
            sse.push_str(&Self::format_sse_delta(
                idx + 3,
                ev_type,
                &assistant_msg.id,
                text,
            ));
        }
        visited_nodes.push("llm_stream".to_string());
        turn_state.total_tokens = summary.total_tokens;
        turn_state.finish_reason = Some(summary.finish_reason.clone());
        turn_state.message_count += 1;
        turn_state.ttft_ms = ttft_ms;
        turn_state.duration_ms = duration_ms;
        let done_values = turn_state.to_values_json(
            &visited_nodes,
            ai_runtime::graph::GraphRunStatus::Completed,
        );
        self.save_turn_checkpoint(
            conv_id,
            &run_id,
            "done",
            ai_runtime::graph::GraphRunStatus::Completed,
            "llm_stream",
            Vec::new(),
            &visited_nodes,
            done_values.clone(),
        );
        sse.push_str(&Self::format_sse_state_update(
            events.len() + 3,
            &run_id,
            &[],
            &done_values,
        ));
        sse.push_str(&Self::format_sse_run_completed(
            events.len() + 4,
            &run_id,
            &assistant_msg.id,
            &summary.finish_reason,
            ttft_ms,
            duration_ms,
        ));
        HttpResponse::sse(200, sse)
    }

    /// True incremental HTTP/1.1 chunked SSE streaming for live TCP connections.
    /// Returns `Ok(())` once the chunked SSE response has been written to `stream`,
    /// or `Err(HttpResponse)` if validation/auth failed before headers were sent.
    pub(crate) fn handle_stream_message_live(
        &self,
        req: &HttpRequest,
        conv_id: &str,
        stream: &mut TcpStream,
    ) -> Result<(), HttpResponse> {
        let PreparedChatTurn {
            principal,
            chosen_model_id,
            user_msg_id,
            user_text,
            is_first_turn,
            stream_req,
            mut turn_state,
            mut visited_nodes,
        } = self.prepare_chat_stream_turn(req, conv_id)?;

        let stream_msg_id = format!("msg_live_{}", user_msg_id.as_deref().unwrap_or("0"));
        let run_id = format!("run_{}", stream_msg_id);
        let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nX-Accel-Buffering: no\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
        if stream.write_all(headers.as_bytes()).is_err() || stream.flush().is_err() {
            return Ok(());
        }

        let start_frame = Self::format_sse_run_started(&run_id, &stream_msg_id);
        if write_http_chunk(stream, &start_frame).is_err() {
            return Ok(());
        }

        let start_values = turn_state.to_values_json(
            &visited_nodes,
            ai_runtime::graph::GraphRunStatus::Running,
        );
        self.save_turn_checkpoint(
            conv_id,
            &run_id,
            "start",
            ai_runtime::graph::GraphRunStatus::Running,
            visited_nodes.last().map(|s| s.as_str()).unwrap_or("router"),
            vec!["llm_stream".to_string()],
            &visited_nodes,
            start_values.clone(),
        );
        let state_start_frame =
            Self::format_sse_state_update(2, &run_id, &["llm_stream"], &start_values);
        if write_http_chunk(stream, &state_start_frame).is_err() {
            return Ok(());
        }

        let started_at = std::time::Instant::now();
        let mut ttft_ms: Option<u64> = None;
        let mut seq: usize = 3;
        let mut client_alive = true;
        let stream_result = stream_chat_completion_incremental(&stream_req, |ev| {
            let maybe_frame = match ev {
                LlmStreamEvent::ReasoningDelta(r) if !r.is_empty() => Some(("reasoning", r)),
                LlmStreamEvent::ContentDelta(c) if !c.is_empty() => Some(("delta", c)),
                _ => None,
            };
            if let Some((ev_type, text)) = maybe_frame {
                if ttft_ms.is_none() {
                    ttft_ms = Some(started_at.elapsed().as_millis() as u64);
                }
                let frame = Self::format_sse_delta(seq, ev_type, &stream_msg_id, &text);
                seq += 1;
                if write_http_chunk(stream, &frame).is_err() {
                    client_alive = false;
                    return false;
                }
            }
            true
        });
        let duration_ms = Some(started_at.elapsed().as_millis() as u64);

        match stream_result {
            Ok(summary) => {
                self.record_chat_quota_if_needed(
                    &principal.user_id,
                    &chosen_model_id,
                    summary.total_tokens,
                );
                let final_msg_id = if !summary.content.is_empty() {
                    self.conversations
                        .add_message(conv_id, "assistant", &summary.content)
                        .map(|m| m.id)
                        .unwrap_or_else(|_| stream_msg_id.clone())
                } else {
                    stream_msg_id.clone()
                };
                if is_first_turn {
                    self.maybe_spawn_auto_title(
                        &principal.user_id,
                        conv_id,
                        &user_text,
                        &summary.content,
                        &stream_req,
                    );
                }
                visited_nodes.push("llm_stream".to_string());
                turn_state.total_tokens = summary.total_tokens;
                turn_state.finish_reason = Some(summary.finish_reason.clone());
                turn_state.message_count += 1;
                turn_state.ttft_ms = ttft_ms;
                turn_state.duration_ms = duration_ms;
                let done_values = turn_state.to_values_json(
                    &visited_nodes,
                    ai_runtime::graph::GraphRunStatus::Completed,
                );
                self.save_turn_checkpoint(
                    conv_id,
                    &run_id,
                    "done",
                    ai_runtime::graph::GraphRunStatus::Completed,
                    "llm_stream",
                    Vec::new(),
                    &visited_nodes,
                    done_values.clone(),
                );
                if client_alive {
                    let state_done_frame =
                        Self::format_sse_state_update(seq, &run_id, &[], &done_values);
                    seq += 1;
                    let _ = write_http_chunk(stream, &state_done_frame);
                    let done_frame = Self::format_sse_run_completed(
                        seq,
                        &run_id,
                        &final_msg_id,
                        &summary.finish_reason,
                        ttft_ms,
                        duration_ms,
                    );
                    let _ = write_http_chunk(stream, &done_frame);
                    let _ = stream.write_all(b"0\r\n\r\n");
                    let _ = stream.flush();
                }
            }
            Err(err) => {
                if client_alive {
                    let err_frame = format!(
                        "id: {}-0\nevent: error\ndata: {{\"type\":\"error\",\"run_id\":{},\"message\":{}}}\n\n",
                        seq,
                        json_string(&run_id),
                        json_string(&err),
                    );
                    let _ = write_http_chunk(stream, &err_frame);
                    let _ = stream.write_all(b"0\r\n\r\n");
                    let _ = stream.flush();
                }
            }
        }
        let _ = stream.shutdown(std::net::Shutdown::Write);
        Ok(())
    }

    fn verify_internal_secret(&self, req: &HttpRequest) -> Result<(), HttpResponse> {
        let expected = self.config.app_secret_key.trim();
        if expected.is_empty() {
            return Err(HttpResponse::error(
                503,
                "INTERNAL_SECRET_UNSET",
                "internal secret not configured",
            ));
        }
        let provided = req.header("x-internal-secret").unwrap_or("").trim();
        if !crate::crypto::constant_time_eq(provided.as_bytes(), expected.as_bytes()) {
            return Err(HttpResponse::error(403, "FORBIDDEN", "invalid internal secret"));
        }
        Ok(())
    }

    /// Internal low-latency voice prepare endpoint: runs auth, routing graph (`voice_fast`,
    /// `force_disable_thinking=true`, `chitchat` role binding), persists user message, and
    /// returns the resolved upstream URL + OpenAI payload so `voice-media` can stream directly
    /// over its persistent HTTP/2 keep-alive connection pool without spawning `curl`.
    pub(crate) fn handle_voice_prepare(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.verify_internal_secret(req) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let conv_id = json
            .get_str("thread_id")
            .or_else(|| json.get_str("conversation_id"))
            .unwrap_or("")
            .trim()
            .to_string();
        if json.get_bool("warmup").unwrap_or(false) {
            return self.handle_voice_warmup(req, &json, &conv_id);
        }
        if conv_id.is_empty() {
            return HttpResponse::error(400, "MISSING_THREAD_ID", "thread_id is required");
        }
        let prepared = match self.prepare_chat_turn_from_json(
            req,
            &json,
            TurnPrepareContext {
                conv_id: &conv_id,
                persist_mode: TurnPersistMode::PersistUserMessage,
                force_voice_mode: false,
            },
        ) {
            Ok(v) => v,
            Err(resp) => return resp,
        };
        let url = match prepared.stream_req.chat_completions_url() {
            Ok(u) => u,
            Err(err) => return HttpResponse::error(400, "INVALID_UPSTREAM", &err),
        };
        let payload_json =
            crate::modules::llm_stream::build_stream_request_payload(&prepared.stream_req);
        let api_key = prepared.stream_req.api_key.as_deref().unwrap_or("");
        let user_msg_id = prepared.user_msg_id.as_deref().unwrap_or("");
        HttpResponse::json(
            200,
            format!(
                r#"{{"url":{},"api_key":{},"payload_json":{},"model_id":{},"user_message_id":{},"user_id":{},"is_first_turn":{}}}"#,
                json_string(&url),
                json_string(api_key),
                json_string(&payload_json),
                json_string(&prepared.chosen_model_id),
                json_string(user_msg_id),
                json_string(&prepared.principal.user_id),
                prepared.is_first_turn,
            ),
        )
    }

    /// Side-effect-free voice warmup prepare: shares the unified turn builder (auth, routing graph,
    /// model resolution, and voice history trimming) with `TurnPersistMode::DryRunWarmup`.
    fn handle_voice_warmup(
        &self,
        req: &HttpRequest,
        json: &crate::json::JsonValue,
        conv_id: &str,
    ) -> HttpResponse {
        let prepared = match self.prepare_chat_turn_from_json(
            req,
            json,
            TurnPrepareContext {
                conv_id,
                persist_mode: TurnPersistMode::DryRunWarmup,
                force_voice_mode: true,
            },
        ) {
            Ok(v) => v,
            Err(resp) => return resp,
        };
        let url = match prepared.stream_req.chat_completions_url() {
            Ok(u) => u,
            Err(err) => return HttpResponse::error(400, "INVALID_UPSTREAM", &err),
        };
        let payload_json =
            crate::modules::llm_stream::build_stream_request_payload(&prepared.stream_req);
        let api_key = prepared.stream_req.api_key.as_deref().unwrap_or("");
        HttpResponse::json(
            200,
            format!(
                r#"{{"url":{},"api_key":{},"payload_json":{},"model_id":{},"warmup":true}}"#,
                json_string(&url),
                json_string(api_key),
                json_string(&payload_json),
                json_string(&prepared.chosen_model_id),
            ),
        )
    }

    /// Internal voice turn persistence endpoint: commits the final assistant reply (and optional
    /// user greeting text for greeting fast-path turns), records token quota usage, and triggers
    /// auto-title generation on the first voice turn when the conversation still has a default title.
    pub(crate) fn handle_voice_commit(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.verify_internal_secret(req) {
            return resp;
        }
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let conv_id = json
            .get_str("thread_id")
            .or_else(|| json.get_str("conversation_id"))
            .unwrap_or("")
            .trim();
        if conv_id.is_empty() {
            return HttpResponse::error(400, "MISSING_THREAD_ID", "thread_id is required");
        }
        let is_admin = principal.role == Role::Admin;
        let conv = match self
            .conversations
            .get_conversation_for_user(conv_id, &principal.user_id, is_admin)
        {
            Ok(c) => c,
            Err(e) => {
                let code = if matches!(e, ConversationError::Forbidden) {
                    403
                } else {
                    404
                };
                return HttpResponse::error(code, "CONVERSATION_ACCESS_ERROR", &e.to_string());
            }
        };
        let user_text_opt = json
            .get_str("user_text")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());
        if let Some(user_text) = user_text_opt {
            if let Err(e) = self.conversations.add_message(&conv.id, "user", user_text) {
                return HttpResponse::error(500, "MESSAGE_ERROR", &e.to_string());
            }
        }
        let assistant_text = json.get_str("assistant_text").unwrap_or("").trim();
        if !assistant_text.is_empty() {
            if let Err(e) = self
                .conversations
                .add_message(&conv.id, "assistant", assistant_text)
            {
                return HttpResponse::error(500, "MESSAGE_ERROR", &e.to_string());
            }
        }
        let model_id_opt = json
            .get_str("model_id")
            .filter(|s| !s.trim().is_empty());
        let total_tokens = json.get_u64("total_tokens").unwrap_or(0);
        if total_tokens > 0 {
            if let Some(model_id) = model_id_opt {
                self.record_chat_quota_if_needed(&principal.user_id, model_id, total_tokens);
            }
        }

        let is_default_title = conv.title.trim().is_empty()
            || matches!(
                conv.title.trim(),
                "新对话" | "新语音对话" | "语音对话" | "New Chat" | "New Conversation" | "Untitled"
            );
        if !assistant_text.is_empty() && is_default_title {
            let msgs = self.conversations.get_messages(&conv.id);
            let non_system_count = msgs.iter().filter(|m| m.role != "system").count();
            let is_first_turn = json
                .get_bool("is_first_turn")
                .unwrap_or(non_system_count <= 2);
            if is_first_turn {
                let effective_user_text = user_text_opt.or_else(|| {
                    msgs.iter()
                        .rev()
                        .find(|m| m.role == "user")
                        .map(|m| m.content.as_str())
                });
                if let Some(u_text) = effective_user_text.filter(|s| !s.trim().is_empty()) {
                    if let Ok((_chosen, target)) = self
                        .model_catalog
                        .resolve_chat_target(&principal.user_id, model_id_opt)
                    {
                        let base_req = StreamChatRequest::from_target(&target, Vec::new(), true);
                        self.maybe_spawn_auto_title(
                            &principal.user_id,
                            &conv.id,
                            u_text,
                            assistant_text,
                            &base_req,
                        );
                    }
                }
            }
        }
        HttpResponse::json(200, r#"{"ok":true}"#.to_string())
    }
}
