//! Internal voice RPC handlers (prepare, warmup, commit) for [`GatewayApp`].

use crate::auth::Role;
use crate::conversations::ConversationError;
use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_string, parse_json};
use crate::modules::llm_stream::StreamChatRequest;

use super::{TurnPersistMode, TurnPrepareContext};

impl GatewayApp {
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
    pub(crate) async fn handle_voice_prepare(&self, req: &HttpRequest) -> HttpResponse {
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
            return self.handle_voice_warmup(req, &json, &conv_id).await;
        }
        if conv_id.is_empty() {
            return HttpResponse::error(400, "MISSING_THREAD_ID", "thread_id is required");
        }
        let prepared = match self
            .prepare_chat_turn_from_json(
                req,
                &json,
                TurnPrepareContext {
                    conv_id: &conv_id,
                    persist_mode: TurnPersistMode::PersistUserMessage,
                    force_voice_mode: false,
                },
            )
            .await
        {
            Ok(v) => v,
            Err(resp) => return resp,
        };
        if let Some(pg) = self.pg.clone() {
            let remote_text = prepared.user_text.trim().to_string();
            if !remote_text.is_empty() {
                let thread_id = conv_id.clone();
                if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    handle.spawn(async move {
                        if let Ok(Some(active_call_id)) =
                            crate::domains::pstn::recording_store::find_active_call_id_by_thread(
                                &pg, &thread_id,
                            )
                            .await
                        {
                            let _ = crate::domains::pstn::store::append_call_event(
                                &pg,
                                &active_call_id,
                                "remote_asr",
                                "remote",
                                &remote_text,
                                "{}",
                            )
                            .await;
                        }
                    });
                }
            }
        }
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
    async fn handle_voice_warmup(
        &self,
        req: &HttpRequest,
        json: &crate::json::JsonValue,
        conv_id: &str,
    ) -> HttpResponse {
        let prepared = match self
            .prepare_chat_turn_from_json(
                req,
                json,
                TurnPrepareContext {
                    conv_id,
                    persist_mode: TurnPersistMode::DryRunWarmup,
                    force_voice_mode: true,
                },
            )
            .await
        {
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
    pub(crate) async fn handle_voice_commit(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.verify_internal_secret(req) {
            return resp;
        }
        let principal = match self.authenticate(req).await {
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
            .await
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
            if let Err(e) = self
                .conversations
                .add_message(&conv.id, "user", user_text)
                .await
            {
                return HttpResponse::error(500, "MESSAGE_ERROR", &e.to_string());
            }
        }
        let assistant_text = json.get_str("assistant_text").unwrap_or("").trim();
        if !assistant_text.is_empty() {
            let assistant_msg_id = match self
                .conversations
                .add_message(&conv.id, "assistant", assistant_text)
                .await
            {
                Ok(m) => m.id,
                Err(e) => return HttpResponse::error(500, "MESSAGE_ERROR", &e.to_string()),
            };
            if let Some(u_text) = user_text_opt {
                self.enqueue_post_turn_outbox(
                    &principal.user_id,
                    &conv.id,
                    &assistant_msg_id,
                    "voice",
                    u_text,
                    assistant_text,
                )
                .await;
            }
        }
        if let Some(ref pg) = self.pg {
            if let Ok(Some(active_call_id)) =
                crate::domains::pstn::recording_store::find_active_call_id_by_thread(pg, &conv.id)
                    .await
            {
                if let Some(u_text) = user_text_opt {
                    let _ = crate::domains::pstn::store::append_call_event(
                        pg,
                        &active_call_id,
                        "remote_asr",
                        "remote",
                        u_text,
                        "{}",
                    )
                    .await;
                }
                if !assistant_text.is_empty() {
                    let _ = crate::domains::pstn::store::append_call_event(
                        pg,
                        &active_call_id,
                        "ai_utterance",
                        "ai",
                        assistant_text,
                        "{}",
                    )
                    .await;
                }
            }
        }
        let model_id_opt = json
            .get_str("model_id")
            .filter(|s| !s.trim().is_empty());
        let total_tokens = json.get_u64("total_tokens").unwrap_or(0);
        if total_tokens > 0 {
            if let Some(model_id) = model_id_opt {
                self.record_chat_quota_if_needed(&principal.user_id, model_id, total_tokens)
                    .await;
            }
        }

        let is_default_title = conv.title.trim().is_empty()
            || matches!(
                conv.title.trim(),
                "新对话" | "新语音对话" | "语音对话" | "New Chat" | "New Conversation" | "Untitled"
            );
        if !assistant_text.is_empty() && is_default_title {
            let msgs = self.conversations.get_recent_messages(&conv.id, 6).await;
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
                        .await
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
