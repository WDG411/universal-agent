//! Conversation and message CRUD handlers for [`GatewayApp`].

use crate::auth::{AuthService, Role};
use crate::conversations::{ComplianceStatus, ConversationError};
use crate::http::{format_unix_iso, GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_opt_string, json_string, parse_json};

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

    pub(crate) async fn handle_list_conversations(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let items = self.conversations.list_conversations(&principal.user_id).await;
        let serialized: Vec<String> = items.iter().map(Self::conversation_dto_json).collect();
        HttpResponse::json(200, format!("[{}]", serialized.join(",")))
    }

    pub(crate) async fn handle_android_chat_thread_list(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let items = self.conversations.list_conversations(&principal.user_id).await;
        let serialized: Vec<String> = items.iter().map(Self::conversation_dto_json).collect();
        HttpResponse::json(200, format!(r#"{{"threads":[{}]}}"#, serialized.join(",")))
    }

    pub(crate) async fn handle_create_conversation(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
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
            .create_conversation(&principal.user_id, title, model_id, None)
            .await;
        HttpResponse::json(201, Self::conversation_dto_json(&c))
    }

    pub(crate) async fn handle_update_compliance(&self, req: &HttpRequest, conv_id: &str) -> HttpResponse {
        let principal = match self.authenticate(req).await {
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
            .await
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

    pub(crate) async fn handle_delete_conversation(&self, req: &HttpRequest, conv_id: &str) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let is_admin = principal.role == Role::Admin;
        match self
            .conversations
            .delete_conversation(conv_id, &principal.user_id, is_admin)
            .await
        {
            Ok(()) => HttpResponse::json(200, r#"{"deleted":true}"#.to_string()),
            Err(ConversationError::Forbidden) => {
                HttpResponse::error(403, "FORBIDDEN", "not conversation owner")
            }
            Err(e) => HttpResponse::error(404, "NOT_FOUND", &e.to_string()),
        }
    }

    pub(crate) async fn handle_list_messages(&self, req: &HttpRequest, conv_id: &str) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let is_admin = principal.role == Role::Admin;
        if let Err(e) =
            self.conversations
                .get_conversation_for_user(conv_id, &principal.user_id, is_admin)
                .await
        {
            let code = if matches!(e, ConversationError::Forbidden) {
                403
            } else {
                404
            };
            return HttpResponse::error(code, "CONVERSATION_ACCESS_ERROR", &e.to_string());
        }
        let raw_msgs = self.conversations.get_messages(conv_id).await;
        let tool_calls = self.conversations.get_tool_calls(conv_id).await;
        let mut tools_by_msg: std::collections::HashMap<String, Vec<serde_json::Value>> =
            std::collections::HashMap::new();
        for tc in tool_calls {
            let args: serde_json::Value = serde_json::from_str::<serde_json::Value>(&tc.arguments_json)
                .ok()
                .filter(|v| v.is_object())
                .unwrap_or_else(|| serde_json::json!({}));
            let res_val: Option<serde_json::Value> = tc
                .result_json
                .as_deref()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());
            let (output, is_error, sources) = match res_val {
                Some(serde_json::Value::Object(ref obj)) => {
                    let out = obj
                        .get("output")
                        .and_then(|v| v.as_str())
                        .map(ToString::to_string)
                        .or_else(|| tc.result_json.clone());
                    let err = obj
                        .get("is_error")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(tc.status == "failed");
                    let srcs = obj.get("sources").cloned();
                    (out, err, srcs)
                }
                _ => (tc.result_json.clone(), tc.status == "failed", None),
            };
            let mut item = serde_json::json!({
                "tool_call_id": tc.id,
                "name": tc.tool_name,
                "args": args,
                "output": output,
                "is_error": is_error,
            });
            if let Some(srcs) = sources {
                if let Some(map) = item.as_object_mut() {
                    map.insert("sources".to_string(), srcs);
                }
            }
            tools_by_msg
                .entry(tc.message_id.clone())
                .or_default()
                .push(item);
        }

        let msgs: Vec<serde_json::Value> = raw_msgs
            .iter()
            .map(|m| {
                if m.compliance_status.is_violation() {
                    let reason = m
                        .compliance_reason
                        .as_deref()
                        .unwrap_or("compliance_violation");
                    let notice = format!("该消息未通过合规审核（{reason}），内容已屏蔽。");
                    return serde_json::json!({
                        "id": m.id,
                        "conversation_id": m.conversation_id,
                        "role": m.role,
                        "content": "",
                        "reasoning": serde_json::Value::Null,
                        "tool_calls": [],
                        "compliance_violation": {
                            "violated_rules": [reason],
                            "reason": reason,
                            "notice": notice,
                        },
                        "duration_ms": m.duration_ms,
                        "created_at": format_unix_iso(m.created_at),
                    });
                }
                let tc_list = tools_by_msg.remove(&m.id).unwrap_or_default();
                serde_json::json!({
                    "id": m.id,
                    "conversation_id": m.conversation_id,
                    "role": m.role,
                    "content": m.content,
                    "reasoning": m.reasoning_content,
                    "tool_calls": tc_list,
                    "compliance_violation": serde_json::Value::Null,
                    "duration_ms": m.duration_ms,
                    "created_at": format_unix_iso(m.created_at),
                })
            })
            .collect();

        let pending_interrupt = if let Some(ref pg) = self.pg {
            let store = crate::modules::conversations_pg::PgRunTrackingStore::new(pg.clone());
            store
                .list_pending_hitl_for_thread(conv_id)
                .await
                .ok()
                .and_then(|list| list.into_iter().next())
                .map(|rec| super::tools::format_pending_interrupt_value(&rec))
        } else {
            None
        };

        let body = serde_json::json!({
            "thread_id": conv_id,
            "messages": msgs,
            "pending_interrupt": pending_interrupt,
        })
        .to_string();
        HttpResponse::json(200, body)
    }

    pub(crate) async fn handle_android_chat_thread_pin(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let conv_id = json
            .get_str("thread_id")
            .or_else(|| json.get_str("id"))
            .unwrap_or("");
        self.handle_patch_conversation(req, conv_id).await
    }

    pub(crate) async fn handle_android_chat_thread_delete(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let conv_id = json
            .get_str("thread_id")
            .or_else(|| json.get_str("id"))
            .unwrap_or("");
        self.handle_delete_conversation(req, conv_id).await
    }

    pub(crate) async fn handle_android_chat_thread_messages(&self, req: &HttpRequest) -> HttpResponse {
        let conv_id = req
            .path
            .split_once('?')
            .and_then(|(_, q)| {
                q.split('&')
                    .find_map(|kv| kv.strip_prefix("thread_id="))
            })
            .unwrap_or("");
        self.handle_list_messages(req, conv_id).await
    }
}
