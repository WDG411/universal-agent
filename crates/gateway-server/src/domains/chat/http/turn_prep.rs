//! Chat/voice turn preparation (routing graph, model catalog, Redis memory, Milvus RAG, context
//! window trimming) and asynchronous auto-title generation for [`GatewayApp`].

use crate::auth::Role;
use crate::conversations::ConversationError;
use crate::domains::console::http::resolve_system_prompt_value;
use crate::domains::pstn::summary::{is_pstn_ui_card_message, KICKOFF_NOTE_PREFIX};
use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::json::parse_json;
use crate::modules::llm_stream::{
    stream_chat_completion_incremental, StreamChatMessage, StreamChatRequest,
};

use super::{PreparedChatTurn, TurnPersistMode, TurnPrepareContext};

const TURN_PREP_RECENT_MESSAGES_LIMIT: usize = 40;

pub(crate) fn should_run_turn_rag(
    voice_mode: bool,
    voice_rag_enabled: bool,
    kb_ids: &[String],
    persist_user_message: bool,
) -> bool {
    (!voice_mode || voice_rag_enabled) && !kb_ids.is_empty() && persist_user_message
}

pub(crate) fn format_rag_context_block(
    rag_hits: &[crate::http_knowledge::RetrievalCandidate],
) -> String {
    if rag_hits.is_empty() {
        return String::new();
    }
    let mut out = String::from("[参考知识库片段]\n");
    for (idx, hit) in rag_hits.iter().enumerate() {
        let source_label = if hit.file_name.is_empty() {
            "知识库文档"
        } else {
            hit.file_name.as_str()
        };
        let sec = if hit.section_path.is_empty() {
            String::new()
        } else {
            format!(" / {}", hit.section_path.join(" > "))
        };
        out.push_str(&format!(
            "[{}] ({}{}, score={:.2}) {}\n",
            idx + 1,
            source_label,
            sec,
            hit.score,
            hit.content
        ));
    }
    out
}

async fn resolve_admin_system_prompt(
    pg: Option<&crate::pg::PgClient>,
    voice_mode: bool,
    preferred_role: &str,
) -> Option<String> {
    let candidates: &[&str] = if voice_mode {
        &["voice"]
    } else if preferred_role == "chitchat" {
        &["chitchat", "chat", "normal"]
    } else {
        &["chat", "normal"]
    };
    resolve_system_prompt_value(pg, candidates).await
}

impl GatewayApp {
    pub(crate) async fn prepare_chat_stream_turn(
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
        .await
    }

    pub(crate) async fn prepare_chat_turn_from_json(
        &self,
        req: &HttpRequest,
        json: &crate::json::JsonValue,
        ctx: TurnPrepareContext<'_>,
    ) -> Result<PreparedChatTurn, HttpResponse> {
        let principal = self.authenticate(req).await?;
        let is_admin = principal.role == Role::Admin;
        let check_conv = match ctx.persist_mode {
            TurnPersistMode::PersistUserMessage => true,
            TurnPersistMode::DryRunWarmup => !ctx.conv_id.is_empty(),
        };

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
        let mut kb_ids: Vec<String> = json
            .get("kb_ids")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .take(20)
                    .collect()
            })
            .unwrap_or_default();

        // Concurrently verify conversation ownership, knowledge feature switch, and role bindings.
        let conv_check_fut = async {
            if check_conv {
                self.conversations
                    .get_conversation_for_user(ctx.conv_id, &principal.user_id, is_admin)
                    .await
                    .map(|_| ())
            } else {
                Ok(())
            }
        };
        let kb_switch_fut = async {
            if kb_ids.is_empty() {
                true
            } else {
                self.is_api_switch_enabled("knowledge_entry").await
            }
        };
        let bindings_fut = self.model_catalog.list_role_bindings(&principal.user_id);

        let (conv_res, kb_enabled, bindings_res) =
            tokio::join!(conv_check_fut, kb_switch_fut, bindings_fut);

        if let Err(e) = conv_res {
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
        if !kb_enabled {
            kb_ids.clear();
        }
        let kb_count = kb_ids.len();
        let bindings = bindings_res.unwrap_or_default();
        let chitchat_model_id = bindings
            .iter()
            .find(|b| b.role == "chitchat")
            .map(|b| b.model_id.clone());
        let router_model_id = json
            .get("models")
            .and_then(|m| m.get_str("router"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                bindings
                    .iter()
                    .find(|b| b.role == "router")
                    .map(|b| b.model_id.clone())
            });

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
        let mut routing_outcome = routing_graph
            .execute(
                graph_thread_id,
                "routing",
                &mut turn_state,
                &cancel,
                |s, visited, status| s.to_values_json(visited, status),
                |_| {},
            )
            .map_err(|e| HttpResponse::error(500, "GRAPH_ERROR", &e.to_string()))?;

        // Real LLM Intent Router: when a router model (or chitchat model) is bound and the admin
        // `router` prompt is active, classify `chitchat` vs `normal` via LLM instead of relying
        // solely on static keyword matching.
        let mut router_title: Option<String> = None;
        let effective_router_hint = router_model_id.as_deref().or(chitchat_model_id.as_deref());
        if !voice_mode
            && kb_count == 0
            && matches!(ctx.persist_mode, TurnPersistMode::PersistUserMessage)
            && effective_router_hint.is_some()
        {
            if let Some(router_prompt) =
                resolve_system_prompt_value(self.pg.as_ref(), &["router"]).await
            {
                if let Ok((_r_model, r_target)) = self
                    .model_catalog
                    .resolve_chat_target(&principal.user_id, effective_router_hint)
                    .await
                {
                    let router_msgs = vec![
                        StreamChatMessage::new("system", router_prompt),
                        StreamChatMessage::new(
                            "user",
                            format!(
                                "用户输入：{}\n请仅输出 JSON：{{\"route\":\"chitchat|normal\",\"title\":\"可选简短标题\"}}",
                                content.chars().take(400).collect::<String>()
                            ),
                        ),
                    ];
                    let mut router_req = StreamChatRequest::from_target(&r_target, router_msgs, true);
                    router_req.temperature = Some(0.0);
                    router_req.max_tokens = Some(64);
                    router_req.tools_json = None;
                    router_req.include_usage = false;
                    router_req.timeout_secs = 4;
                    if let Ok(Ok(summary)) = tokio::time::timeout(
                        std::time::Duration::from_secs(4),
                        stream_chat_completion_incremental(&router_req, |_| true),
                    )
                    .await
                    {
                        if let Some(decision) = super::tools::parse_router_decision(&summary.content)
                        {
                            router_title = decision.title;
                            if decision.route == "chitchat" {
                                turn_state.route = ai_runtime::graph::TurnRoute::Chitchat;
                                turn_state.preferred_role = "chitchat";
                                turn_state.allow_rag = false;
                                turn_state.allow_tools = false;
                                routing_outcome.visited_nodes =
                                    vec!["router".to_string(), "chitchat".to_string()];
                            } else {
                                turn_state.route = ai_runtime::graph::TurnRoute::Normal;
                                turn_state.preferred_role = "normal";
                                turn_state.allow_tools = true;
                                routing_outcome.visited_nodes =
                                    vec!["router".to_string(), "normal".to_string()];
                            }
                        }
                    }
                }
            }
        }

        let effective_requested = if turn_state.preferred_role == "chitchat" {
            chitchat_model_id.as_deref().or(requested_model)
        } else {
            requested_model
        };

        // Resolve user's real configured model & platform API key (ZERO fake models)
        let (chosen_model, target) = self
            .model_catalog
            .resolve_chat_target(&principal.user_id, effective_requested)
            .await
            .map_err(|msg| HttpResponse::error(400, "NO_MODEL_CONFIGURED", &msg))?;

        let (user_msg_id, raw_messages, is_first_turn) = match ctx.persist_mode {
            TurnPersistMode::PersistUserMessage => {
                let user_msg = self
                    .conversations
                    .add_message(ctx.conv_id, "user", content)
                    .await
                    .map_err(|e| HttpResponse::error(500, "MESSAGE_ERROR", &e.to_string()))?;
                let raw = self
                    .conversations
                    .get_recent_messages(ctx.conv_id, TURN_PREP_RECENT_MESSAGES_LIMIT)
                    .await;
                let first = raw.len() <= 2;
                (Some(user_msg.id), raw, first)
            }
            TurnPersistMode::DryRunWarmup => {
                let raw = if ctx.conv_id.is_empty() {
                    Vec::new()
                } else {
                    self.conversations
                        .get_recent_messages(ctx.conv_id, TURN_PREP_RECENT_MESSAGES_LIMIT)
                        .await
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
        let mut captured_rag_hits: Vec<crate::http_knowledge::RetrievalCandidate> = Vec::new();
        if !has_leading_system {
            let has_custom = custom_system_prompt
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_some();
            let admin_prompt_fut = async {
                if !has_custom {
                    resolve_admin_system_prompt(
                        self.pg.as_ref(),
                        voice_mode,
                        &turn_state.preferred_role,
                    )
                    .await
                } else {
                    None
                }
            };
            let memories_fut = async {
                if voice_mode {
                    return Vec::new();
                }
                let mut memories = self.redis_cache.get_user_memories(&principal.user_id).await;
                if memories.is_empty() {
                    if let (Some(ref pg), Ok(uid)) = (
                        self.pg.as_ref(),
                        principal.user_id.trim().parse::<i64>(),
                    ) {
                        if let Ok(rows) = pg
                            .query_params(
                                "SELECT id::text AS id, category, content \
                                 FROM memory.entries \
                                 WHERE user_id = $1 AND status = 'active' \
                                 ORDER BY importance DESC, updated_at DESC \
                                 LIMIT 6",
                                &[&uid],
                            )
                            .await
                        {
                            for (idx, row) in rows.iter().enumerate() {
                                let category = row.get_str("category");
                                let content_val = row.get_str("content");
                                let trimmed = content_val.trim();
                                if trimmed.is_empty() {
                                    continue;
                                }
                                let short_id: String = row.get_str("id").chars().take(8).collect();
                                let fact_key = if short_id.is_empty() {
                                    format!("{}.{}", category, idx + 1)
                                } else {
                                    format!("{}.{}", category, short_id)
                                };
                                self.redis_cache
                                    .put_user_memory(&principal.user_id, &fact_key, trimmed)
                                    .await;
                                memories.push((fact_key, trimmed.to_string()));
                            }
                        }
                    }
                }
                memories
            };
            let rag_fut = async {
                if should_run_turn_rag(
                    voice_mode,
                    self.config.voice_rag_enabled,
                    &kb_ids,
                    matches!(ctx.persist_mode, TurnPersistMode::PersistUserMessage),
                ) {
                    if let (Some(ref pg), Ok(uid)) = (
                        self.pg.as_ref(),
                        principal.user_id.trim().parse::<i64>(),
                    ) {
                        return super::tools::retrieve_rag_candidates(
                            self, pg, uid, &kb_ids, content, 5,
                        )
                        .await;
                    }
                }
                Vec::new()
            };

            let (admin_prompt, memories, rag_hits) =
                tokio::join!(admin_prompt_fut, memories_fut, rag_fut);

            let mut sys_prompt = ai_runtime::context::build_system_prompt(
                custom_system_prompt,
                admin_prompt.as_deref(),
            )
            .unwrap_or_default();
            if !memories.is_empty() {
                if !sys_prompt.is_empty() {
                    sys_prompt.push_str("\n\n");
                }
                sys_prompt.push_str("[用户长期记忆]\n");
                for (k, v) in memories.into_iter().take(6) {
                    sys_prompt.push_str(&format!("- {}: {}\n", k, v));
                }
            }
            if !rag_hits.is_empty() {
                if !sys_prompt.is_empty() {
                    sys_prompt.push_str("\n\n");
                }
                sys_prompt.push_str(&format_rag_context_block(&rag_hits));
            }
            captured_rag_hits = rag_hits;
            if !sys_prompt.trim().is_empty() {
                ctx_messages.push(ai_runtime::context::ContextMessage::new("system", sys_prompt));
            }
        }
        // Isolate multi-call PSTN threads: when a thread contains prior call kickoff cards,
        // only feed turns after the most recent kickoff card so earlier calls never bleed in.
        let history_start_idx = raw_messages
            .iter()
            .rposition(|m| m.content.trim_start().starts_with(KICKOFF_NOTE_PREFIX))
            .map(|idx| idx + 1)
            .unwrap_or(0);
        for m in raw_messages.into_iter().skip(history_start_idx) {
            if is_pstn_ui_card_message(&m.content) {
                continue;
            }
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
        } else if !voice_mode && turn_state.allow_tools {
            stream_req.tools_json = Some(super::tools::build_chat_tools_json(!kb_ids.is_empty()));
        }
        Ok(PreparedChatTurn {
            principal,
            chosen_model_id: chosen_model.id,
            user_msg_id,
            user_text: content.to_string(),
            is_first_turn,
            kb_ids,
            rag_hits: captured_rag_hits,
            router_title: if is_first_turn { router_title } else { None },
            stream_req,
            turn_state,
            visited_nodes: routing_outcome.visited_nodes,
        })
    }

    /// Spawns a background task on the first turn to auto-generate a short Chinese conversation
    /// title (`WHERE title_source = 'default'`, never overwriting user-renamed threads).
    /// Returns a oneshot receiver carrying the newly applied title so live SSE callers can emit
    /// `event: thread_title` before closing the stream without blocking indefinitely.
    pub(crate) fn maybe_spawn_auto_title(
        &self,
        user_id: &str,
        conv_id: &str,
        user_text: &str,
        assistant_text: &str,
        base_req: &StreamChatRequest,
    ) -> Option<tokio::sync::oneshot::Receiver<Option<String>>> {
        let pg = self.pg.clone()?;
        let uid = user_id.parse::<i64>().ok()?;
        if user_text.trim().is_empty() || assistant_text.trim().is_empty() {
            return None;
        }
        let mut title_req = base_req.clone();
        title_req.disable_thinking = true;
        title_req.max_tokens = Some(48);
        title_req.tools_json = None;
        title_req.include_usage = false;
        title_req.timeout_secs = 20;

        let conv_id_owned = conv_id.to_string();
        let user_text_owned = user_text.to_string();
        let assistant_text_owned = assistant_text.to_string();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let auto_title_prompt =
                    match resolve_system_prompt_value(Some(&pg), &["auto_title"]).await {
                        Some(p) if !p.trim().is_empty() => p,
                        _ => {
                            let _ = done_tx.send(None);
                            return;
                        }
                    };
                title_req.messages = ai_runtime::context::build_auto_title_messages(
                    &auto_title_prompt,
                    &user_text_owned,
                    &assistant_text_owned,
                )
                .into_iter()
                .map(|m| StreamChatMessage::new(m.role, m.content))
                .collect();
                let applied_title = match stream_chat_completion_incremental(&title_req, |_| true).await {
                    Ok(summary) => {
                        if let Some(title) =
                            ai_runtime::context::sanitize_generated_title(&summary.content)
                        {
                            match crate::modules::conversations_pg::PgConversationExt::apply_auto_title(
                                &pg,
                                uid,
                                &conv_id_owned,
                                &title,
                            )
                            .await
                            {
                                Ok(true) => Some(title),
                                Ok(false) => None,
                                Err(err) => {
                                    eprintln!(
                                        "[chat-auto-title] apply_auto_title failed for {}: {}",
                                        conv_id_owned, err
                                    );
                                    None
                                }
                            }
                        } else {
                            None
                        }
                    }
                    Err(err) => {
                        eprintln!(
                            "[chat-auto-title] LLM title generation failed for {}: {}",
                            conv_id_owned, err
                        );
                        None
                    }
                };
                let _ = done_tx.send(applied_title);
            });
            return Some(done_rx);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_run_turn_rag_isolates_voice_mode_by_default_and_allows_text_with_kbs() {
        let kbs = vec!["kb-1".to_string()];
        // Voice mode with default VOICE_RAG_ENABLED=false MUST NOT trigger RAG even with kb_ids
        assert!(!should_run_turn_rag(true, false, &kbs, true));
        // Voice mode explicitly opted in allows RAG
        assert!(should_run_turn_rag(true, true, &kbs, true));
        // Normal text chat with mounted KBs allows RAG
        assert!(should_run_turn_rag(false, false, &kbs, true));
        // Empty kb_ids or dry-run warmup never triggers RAG
        assert!(!should_run_turn_rag(false, false, &[], true));
        assert!(!should_run_turn_rag(false, false, &kbs, false));
    }

    #[test]
    fn format_rag_context_block_includes_file_name_section_path_and_score() {
        assert_eq!(format_rag_context_block(&[]), "");
        let block = format_rag_context_block(&[crate::http_knowledge::RetrievalCandidate {
            parent_id: "p1".to_string(),
            kb_id: "kb1".to_string(),
            doc_id: "d1".to_string(),
            file_name: "架构设计.md".to_string(),
            section_path: vec!["安全".to_string(), "SEC-02".to_string()],
            content: "采用混合信封加密".to_string(),
            score: 0.88,
        }]);
        assert!(block.contains("[参考知识库片段]"));
        assert!(block.contains("架构设计.md / 安全 > SEC-02, score=0.88"));
        assert!(block.contains("采用混合信封加密"));
    }
}
