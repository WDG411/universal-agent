//! Real chat agent tools (`knowledge_search`, `memory_recall`, `get_current_time`, `ask_human`)
//! and HITL interrupt creation/hydration helpers.

use serde_json::{json, Value};

use crate::crypto::unix_now_secs;
use crate::http::{format_unix_iso, GatewayApp};
use crate::http_knowledge::RetrievalCandidate;
use crate::modules::conversations_pg::{NewHitlRequestInput, PgHitlRequestRecord, PgRunTrackingStore};
use crate::modules::llm_stream::{AccumulatedToolCall, StreamChatMessage};
use crate::pg::{escape_pg_like, PgClient};

pub(crate) use super::rag_router::{
    format_rag_tool_output, format_sources_json, parse_router_decision, retrieve_rag_candidates,
};

/// Output of executing a built-in chat tool.
#[derive(Debug, Clone)]
pub(crate) struct ToolExecutionOutput {
    pub output: String,
    pub is_error: bool,
    pub sources: Vec<RetrievalCandidate>,
}

/// Persisted `ask_human` HITL interrupt descriptor ready for SSE `event: interrupt`.
#[derive(Debug, Clone)]
pub(crate) struct CreatedInterrupt {
    pub interrupt_id: String,
    pub kind: String,
    pub title: String,
    pub description: Option<String>,
    pub payload_json: String,
}

/// Builds the assistant `tool_calls` message appended to OpenAI-compatible multi-turn history.
pub(crate) fn build_assistant_tool_calls_message(
    round: usize,
    content: String,
    tool_calls: &[AccumulatedToolCall],
) -> StreamChatMessage {
    let arr: Vec<Value> = tool_calls
        .iter()
        .map(|tc| {
            let tc_id = if tc.id.trim().is_empty() {
                format!("call_{}_{}", round, tc.index)
            } else {
                tc.id.clone()
            };
            let args_str = if tc.arguments.trim().is_empty() {
                "{}"
            } else {
                tc.arguments.trim()
            };
            json!({
                "id": tc_id,
                "type": "function",
                "function": { "name": tc.name, "arguments": args_str }
            })
        })
        .collect();
    StreamChatMessage {
        role: "assistant".to_string(),
        content,
        tool_call_id: None,
        name: None,
        tool_calls_json: Some(Value::Array(arr).to_string()),
    }
}

/// Builds a standardized JSON string persisted into `conversation.tool_calls.result`.
pub(crate) fn build_tool_result_record_json(
    output: &str,
    is_error: bool,
    sources_json: Option<&str>,
) -> String {
    if let Some(sjson) = sources_json {
        let s_val: Value = serde_json::from_str(sjson).unwrap_or_else(|_| json!([]));
        json!({ "output": output, "is_error": is_error, "sources": s_val }).to_string()
    } else {
        json!({ "output": output, "is_error": is_error }).to_string()
    }
}

/// Builds OpenAI-compatible `tools` JSON array for the chat turn.
pub(crate) fn build_chat_tools_json(has_kb: bool) -> String {
    let mut tools = vec![
        json!({
            "type": "function",
            "function": {
                "name": "ask_human",
                "description": "当关键信息缺失、存在多种方案需要用户拍板，或即将执行高风险/不可逆操作前，暂停当前轮次并向用户弹出交互确认卡片。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "kind": {
                            "type": "string",
                            "enum": ["approval", "input", "edit"],
                            "description": "交互类型：approval=批准/拒绝方案，input=让用户补充信息或从选项中选择，edit=让用户修改草稿内容"
                        },
                        "title": {
                            "type": "string",
                            "description": "简短明确的确认卡片标题（不超过30字）"
                        },
                        "description": {
                            "type": "string",
                            "description": "向用户说明背景、影响或需要决定的要点"
                        },
                        "options": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "可选：提供2~4个清晰选项供用户选择"
                        },
                        "draft": {
                            "type": "string",
                            "description": "当 kind=edit 时可提供待用户修改的草稿正文"
                        }
                    },
                    "required": ["kind", "title", "description"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "memory_recall",
                "description": "按关键词检索用户跨会话保存的长期记忆与个人偏好。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "检索关键词"
                        }
                    },
                    "required": ["query"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "get_current_time",
                "description": "获取服务器当前准确的日期、星期与时间（UTC 与北京时间）。",
                "parameters": {
                    "type": "object",
                    "properties": {}
                }
            }
        }),
    ];

    if has_kb {
        tools.insert(
            0,
            json!({
                "type": "function",
                "function": {
                    "name": "knowledge_search",
                    "description": "在当前会话已挂载的知识库中按更精准的查询词补充检索文档片段与来源。",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "query": {
                                "type": "string",
                                "description": "要检索的具体关键词或问题"
                            },
                            "top_k": {
                                "type": "integer",
                                "minimum": 1,
                                "maximum": 8,
                                "description": "返回最相关片段条数（默认4）"
                            }
                        },
                        "required": ["query"]
                    }
                }
            }),
        );
    }

    Value::Array(tools).to_string()
}

/// Parses raw tool arguments into a guaranteed JSON object (`{}` fallback).
pub(crate) fn parse_tool_args_object(raw: &str) -> Value {
    match serde_json::from_str::<Value>(raw.trim()) {
        Ok(Value::Object(map)) => Value::Object(map),
        _ => json!({}),
    }
}

/// Executes a non-interrupting built-in chat tool.
pub(crate) async fn execute_chat_tool(
    app: &GatewayApp,
    user_id: &str,
    kb_ids: &[String],
    tool_name: &str,
    args: &Value,
) -> ToolExecutionOutput {
    match tool_name {
        "knowledge_search" => {
            let query = args
                .get("query")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let top_k = args
                .get("top_k")
                .and_then(|v| v.as_u64())
                .unwrap_or(4) as usize;
            if query.is_empty() {
                return ToolExecutionOutput {
                    output: "缺少检索关键词 query".to_string(),
                    is_error: true,
                    sources: Vec::new(),
                };
            }
            if kb_ids.is_empty() {
                return ToolExecutionOutput {
                    output: "当前会话未选择任何知识库".to_string(),
                    is_error: true,
                    sources: Vec::new(),
                };
            }
            let (Some(ref pg), Ok(uid)) = (app.pg.as_ref(), user_id.trim().parse::<i64>()) else {
                return ToolExecutionOutput {
                    output: "知识库检索服务暂不可用".to_string(),
                    is_error: true,
                    sources: Vec::new(),
                };
            };
            let hits = retrieve_rag_candidates(app, pg, uid, kb_ids, query, top_k).await;
            ToolExecutionOutput {
                output: format_rag_tool_output(&hits),
                is_error: false,
                sources: hits,
            }
        }
        "memory_recall" => {
            let query = args
                .get("query")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let (Some(ref pg), Ok(uid)) = (app.pg.as_ref(), user_id.trim().parse::<i64>()) else {
                return ToolExecutionOutput {
                    output: "记忆库暂不可用".to_string(),
                    is_error: true,
                    sources: Vec::new(),
                };
            };
            let query_res = if query.is_empty() {
                pg.query_params(
                    "SELECT category, content \
                     FROM memory.entries \
                     WHERE user_id = $1 AND status = 'active' \
                     ORDER BY importance DESC, updated_at DESC \
                     LIMIT 8",
                    &[&uid],
                )
                .await
            } else {
                let pattern = format!("%{}%", escape_pg_like(query));
                pg.query_params(
                    "SELECT category, content \
                     FROM memory.entries \
                     WHERE user_id = $1 AND status = 'active' \
                       AND (content ILIKE $2 OR category ILIKE $2) \
                     ORDER BY importance DESC, updated_at DESC \
                     LIMIT 8",
                    &[&uid, &pattern],
                )
                .await
            };
            let rows = match query_res {
                Ok(rows) => rows,
                Err(err) => {
                    eprintln!("[memory_recall] pg query failed for user {uid}: {err}");
                    return ToolExecutionOutput {
                        output: "记忆库查询失败，请稍后重试。".to_string(),
                        is_error: true,
                        sources: Vec::new(),
                    };
                }
            };
            if rows.is_empty() {
                ToolExecutionOutput {
                    output: "未找到匹配的长期记忆。".to_string(),
                    is_error: false,
                    sources: Vec::new(),
                }
            } else {
                let lines: Vec<String> = rows
                    .iter()
                    .map(|r| format!("- [{}] {}", r.get_str("category"), r.get_str("content").trim()))
                    .collect();
                ToolExecutionOutput {
                    output: lines.join("\n"),
                    is_error: false,
                    sources: Vec::new(),
                }
            }
        }
        "get_current_time" => {
            let now = unix_now_secs();
            let utc_iso = format_unix_iso(now);
            let bj_iso = format_unix_iso(now.saturating_add(8 * 3600))
                .trim_end_matches('Z')
                .to_string()
                + "+08:00";
            ToolExecutionOutput {
                output: format!("UTC: {utc_iso}\n北京时间 (UTC+8): {bj_iso}"),
                is_error: false,
                sources: Vec::new(),
            }
        }
        other => ToolExecutionOutput {
            output: format!("未注册的工具：{other}"),
            is_error: true,
            sources: Vec::new(),
        },
    }
}

/// Persists a real pending `conversation.hitl_requests` record for `ask_human`.
pub(crate) async fn create_ask_human_hitl(
    pg: Option<&PgClient>,
    user_id: &str,
    conv_id: &str,
    run_id: &str,
    message_id: Option<&str>,
    tool_call_id: &str,
    args: &Value,
) -> Result<CreatedInterrupt, String> {
    let kind_raw = args
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("approval")
        .trim()
        .to_ascii_lowercase();
    let kind = match kind_raw.as_str() {
        "input" | "edit" | "approval" => kind_raw,
        _ => "approval".to_string(),
    };
    let title = args
        .get("title")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("需要你的确认")
        .chars()
        .take(64)
        .collect::<String>();
    let description = args
        .get("description")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(500).collect::<String>());

    let mut payload_map = serde_json::Map::new();
    payload_map.insert("kind".to_string(), Value::String(kind.clone()));
    payload_map.insert("title".to_string(), Value::String(title.clone()));
    if let Some(ref desc) = description {
        payload_map.insert("description".to_string(), Value::String(desc.clone()));
    }
    payload_map.insert("tool_call_id".to_string(), Value::String(tool_call_id.to_string()));
    payload_map.insert("run_id".to_string(), Value::String(run_id.to_string()));
    if let Some(opts) = args.get("options").and_then(|v| v.as_array()) {
        let clean_opts: Vec<Value> = opts
            .iter()
            .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
            .take(6)
            .map(|s| Value::String(s.to_string()))
            .collect();
        if !clean_opts.is_empty() {
            payload_map.insert("options".to_string(), Value::Array(clean_opts));
        }
    }
    if let Some(draft) = args.get("draft").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
        payload_map.insert("draft".to_string(), Value::String(draft.to_string()));
    }
    let payload_json = Value::Object(payload_map).to_string();

    let Some(pg) = pg else {
        return Err("PostgreSQL 不可用，无法创建人工确认请求".to_string());
    };
    let uid = user_id
        .trim()
        .parse::<i64>()
        .map_err(|_| "无效用户 ID".to_string())?;
    let store = PgRunTrackingStore::new(pg.clone());
    let valid_msg_uuid = message_id
        .map(str::trim)
        .filter(|s| s.len() == 36 && s.chars().filter(|&c| c == '-').count() == 4)
        .map(ToString::to_string);
    let rec = store
        .create_hitl_request(&NewHitlRequestInput {
            thread_id: conv_id.to_string(),
            run_id: None,
            message_id: valid_msg_uuid,
            user_id: uid,
            action_type: format!("ask_human:{kind}"),
            payload_json: payload_json.clone(),
        })
        .await
        .map_err(|e| e.to_string())?;

    Ok(CreatedInterrupt {
        interrupt_id: rec.id,
        kind,
        title,
        description,
        payload_json,
    })
}

/// Converts a pending `PgHitlRequestRecord` into the `InterruptPayload` JSON object expected
/// by Web & Android on `GET /api/chat-thread/messages`.
pub(crate) fn format_pending_interrupt_value(rec: &PgHitlRequestRecord) -> Value {
    let payload: Value = serde_json::from_str(&rec.payload_json).unwrap_or_else(|_| json!({}));
    let kind_from_action = rec
        .action_type
        .strip_prefix("ask_human:")
        .unwrap_or("approval");
    let kind = payload
        .get("kind")
        .and_then(|v| v.as_str())
        .filter(|s| matches!(*s, "approval" | "input" | "edit"))
        .unwrap_or(kind_from_action);
    let title = payload
        .get("title")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("需要你的确认");
    let description = payload
        .get("description")
        .and_then(|v| v.as_str())
        .map(|s| Value::String(s.to_string()))
        .unwrap_or(Value::Null);
    json!({
        "interrupt_id": rec.id,
        "kind": kind,
        "title": title,
        "description": description,
        "payload": payload,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_tools_schema_toggles_knowledge_search() {
        let without_kb: Value = serde_json::from_str(&build_chat_tools_json(false)).unwrap();
        let names_without: Vec<&str> = without_kb
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t.pointer("/function/name").and_then(|n| n.as_str()))
            .collect();
        assert!(names_without.contains(&"ask_human"));
        assert!(names_without.contains(&"memory_recall"));
        assert!(names_without.contains(&"get_current_time"));
        assert!(!names_without.contains(&"knowledge_search"));

        let with_kb: Value = serde_json::from_str(&build_chat_tools_json(true)).unwrap();
        let names_with: Vec<&str> = with_kb
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t.pointer("/function/name").and_then(|n| n.as_str()))
            .collect();
        assert!(names_with.contains(&"knowledge_search"));
    }

    #[test]
    fn parse_tool_args_always_returns_json_object() {
        assert_eq!(parse_tool_args_object(r#"{"query":"rust"}"#), json!({"query": "rust"}));
        assert_eq!(parse_tool_args_object("not json"), json!({}));
        assert_eq!(parse_tool_args_object("[1,2,3]"), json!({}));
    }
}
