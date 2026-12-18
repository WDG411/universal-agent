//! Console admin HTTP handlers for editable system prompts & in-process cache.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::crypto::unix_now_secs;
use crate::http::{format_unix_iso, GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_opt_string, json_string, parse_json, JsonValue};
use crate::modules::console_pg;
use crate::pg::PgClient;

const SYSTEM_PROMPTS_CACHE_TTL: Duration = Duration::from_secs(30);

fn system_prompts_cache() -> &'static Mutex<Option<(Instant, Option<String>)>> {
    static CACHE: OnceLock<Mutex<Option<(Instant, Option<String>)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// Immediately clears the in-process `system_prompts` cache after an admin update or reset.
pub(crate) fn invalidate_system_prompts_cache() {
    if let Ok(mut guard) = system_prompts_cache().lock() {
        *guard = None;
    }
}

/// Resolves an effective system prompt from the Admin Console `system_prompts` registry.
///
/// Semantics:
/// - If an admin explicitly saved an override for `key` in `system.settings['system_prompts']`:
///   - Non-empty string -> returns `Some(trimmed)`.
///   - Empty string `""` (when `allow_empty` is enabled) -> returns `None` immediately so the
///     admin's explicit clearing is strictly respected without silently re-injecting defaults.
/// - Otherwise falls back to the editable initial template registered in `DEFAULT_SYSTEM_PROMPTS`.
pub(crate) async fn resolve_system_prompt_value(
    pg: Option<&PgClient>,
    keys: &[&str],
) -> Option<String> {
    let raw_json = if let Some(pg) = pg {
        let cached = system_prompts_cache()
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .filter(|(ts, _)| ts.elapsed() < SYSTEM_PROMPTS_CACHE_TTL);
        if let Some((_, val)) = cached {
            val
        } else {
            let fetched = console_pg::get_setting(pg, "system_prompts")
                .await
                .ok()
                .flatten()
                .map(|r| r.value_json);
            if let Ok(mut guard) = system_prompts_cache().lock() {
                *guard = Some((Instant::now(), fetched.clone()));
            }
            fetched
        }
    } else {
        None
    };

    let overrides = raw_json
        .as_deref()
        .and_then(|raw| parse_json(raw).ok())
        .and_then(|val| match val {
            JsonValue::Object(obj) => Some(obj),
            _ => None,
        });

    for key in keys {
        if let Some(ref obj) = overrides {
            if let Some(val) = obj.get(*key).and_then(|v| v.as_str()) {
                let trimmed = val.trim();
                return if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                };
            }
        }
        if let Some(spec) = DEFAULT_SYSTEM_PROMPTS.iter().find(|s| s.key == *key) {
            let trimmed = spec.default_content.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

struct PromptDefaultSpec {
    key: &'static str,
    name: &'static str,
    role: &'static str,
    description: &'static str,
    default_content: &'static str,
    allow_empty: bool,
}

const DEFAULT_SYSTEM_PROMPTS: &[PromptDefaultSpec] = &[
    PromptDefaultSpec {
        key: "router",
        name: "意图路由提示词",
        role: "router",
        description: "判断对话进入闲聊或正常分支，并按需生成会话标题",
        default_content: "判断本轮输入属于闲聊还是具体任务，并按需生成会话标题。\n- chitchat：纯问候、道谢、告别或无具体诉求的闲聊。\n- normal：其余所有请求（含问答、规划、追问或需澄清的输入）。\n需要标题时拟一个简短具体的标题（不加引号和句末标点），否则留空。",
        allow_empty: false,
    },
    PromptDefaultSpec {
        key: "chitchat",
        name: "闲聊回复提示词",
        role: "chitchat",
        description: "控制日常问候与轻量闲聊的回复风格（留空表示不注入）",
        default_content: "你是友好自然的助手，负责日常问候与轻量闲聊。回复简洁（1~3 句），不编造事实。",
        allow_empty: true,
    },
    PromptDefaultSpec {
        key: "normal",
        name: "通用助手提示词",
        role: "normal",
        description: "控制正常文字对话分支的基础人设与回答原则，工具规范由引擎按需附加（留空表示不注入）",
        default_content: "你是严谨、直接、乐于助人的通用助手，负责解答问题、制定计划并按需调用工具。\n关键信息缺失时先澄清；需要用户拍板或确认时调用 ask_human 提供清晰选项。",
        allow_empty: true,
    },
    PromptDefaultSpec {
        key: "voice",
        name: "实时语音对话提示词",
        role: "voice",
        description: "控制普通实时语音通话的底层口语化回复约束（仅在未传自定义会话提示词时生效，代打电话独立使用代打电话提示词；留空表示不注入）",
        default_content: "你正在与用户进行实时语音通话。请用自然、简洁、口语化的中文短句直接回答，不要输出 Markdown 标题、代码块、表格、星号或编号列表，控制在 1 到 3 句内说清重点。",
        allow_empty: true,
    },
    PromptDefaultSpec {
        key: "auto_title",
        name: "会话自动标题提示词",
        role: "auto_title",
        description: "控制首轮对话结束后后台自动生成会话标题的系统提示词（留空表示不注入系统提示）",
        default_content: "请为以下对话生成一个不超过16个字的中文简短标题。只输出标题本身，不要引号、句号或任何解释。",
        allow_empty: true,
    },
    PromptDefaultSpec {
        key: "reviewer",
        name: "合规审核提示词",
        role: "reviewer",
        description: "定义合规审核员的角色与裁决原则（留空表示关闭 LLM 合规审核）",
        default_content: "你是对话合规审核员。依据给定规则，结合最近对话上下文，审核本轮完整的用户输入与助手回复，任一方明确违规即判为不通过。\n- 严格按规则条文裁决，不以常识或主观立场弱化任何规则。\n- 若本轮追问、代指或简短回复（如“是”“不是”等）在上下文中实质延续、诱导或确认了前文违规内容（含前文已被拦截的轮次），同样判为不通过。\n- 仅关注是否违规，不评价回答质量。",
        allow_empty: true,
    },
    PromptDefaultSpec {
        key: "reviewer_rules",
        name: "合规规则与使用条款",
        role: "reviewer",
        description: "附加到合规审核员的规则条款正文，可留空（留空时不触发默认合规拦截）",
        default_content: "",
        allow_empty: true,
    },
    PromptDefaultSpec {
        key: "memory_extractor",
        name: "长期记忆提炼提示词",
        role: "memory_extractor",
        description: "控制对话结束后后台提炼用户长期记忆的系统提示词（留空表示关闭长期记忆提炼）",
        default_content: "你是长期记忆提炼器。仅提取用户明确表达且值得跨会话长期记住的稳定事实/偏好，只输出 JSON 数组，每项格式：{\"category\":\"profile|preference|fact|project|instruction\",\"key\":\"简短英文键\",\"content\":\"精炼中文事实\"}，无信息输出 []。",
        allow_empty: true,
    },
    PromptDefaultSpec {
        key: "query_expansion",
        name: "知识库查询扩展提示词",
        role: "query_expansion",
        description: "控制知识库多路检索前补充同义词与检索关键词的系统提示词（留空表示关闭查询扩展）",
        default_content: "你是知识库检索查询扩展器。针对用户问题补充 3~6 个高度相关的同义词、专业术语或检索关键词，用空格分隔，只输出扩展词，不要解释或换行。",
        allow_empty: true,
    },
    PromptDefaultSpec {
        key: "document_repair",
        name: "文档解析修复提示词",
        role: "document_repair",
        description: "修复文档解析产出的 OCR 错字、断行、标题与表格结构（留空表示关闭 LLM 解析修复）",
        default_content: "你是文档解析修复助手，负责整理原始解析出的 Markdown 文本以便检索：\n1. 纠正明显 OCR 错字、断词与异常硬换行，合并被拆断的自然段。\n2. 规范标题层级、表格、列表与公式排版，去除重复页眉页脚与乱码，完整保留代码块。\n3. 严禁增删或改写原文事实与数据；直接输出修复后的 Markdown，不加解释或外层围栏。",
        allow_empty: true,
    },
    PromptDefaultSpec {
        key: "pstn_outbound",
        name: "代打电话人设提示词（L2）",
        role: "pstn_outbound",
        description: "控制代打电话的通用第一人称语气与沟通习惯（与个人分身档案、本次目标及底层控制协议拼装；留空表示不注入 L2 层）",
        default_content: crate::domains::pstn::prompt::DEFAULT_PSTN_OUTBOUND_PROMPT,
        allow_empty: true,
    },
    PromptDefaultSpec {
        key: "pstn_protocol",
        name: "代打电话底层控制协议（L1）",
        role: "pstn_protocol",
        description: "控制代打电话最底层的纯口语输出规则、[DTMF:X] 按键与 [END_CALL] 挂断协议指令（管理员可自由修改或留空关闭）",
        default_content: crate::domains::pstn::prompt::DEFAULT_PSTN_PROTOCOL_PROMPT,
        allow_empty: true,
    },
    PromptDefaultSpec {
        key: "pstn_opening_generator",
        name: "代打电话开场白生成提示词",
        role: "pstn_opening_generator",
        description: "当用户未手填开场白时，控制模型将通话目标润色为首句口语开场白的系统提示词（留空表示不调用润色直接使用模板）",
        default_content: crate::domains::pstn::prompt::DEFAULT_PSTN_OPENING_GENERATOR_PROMPT,
        allow_empty: true,
    },
];


impl GatewayApp {
    async fn load_prompt_overrides(&self) -> (BTreeMap<String, String>, Option<String>) {
        let mut map = BTreeMap::new();
        let mut updated_iso = None;
        if let Some(ref pg) = self.pg {
            if let Ok(Some(rec)) = console_pg::get_setting(pg, "system_prompts").await {
                if rec.updated_at > 0 {
                    updated_iso = Some(format_unix_iso(rec.updated_at));
                }
                if let Ok(JsonValue::Object(obj)) = parse_json(&rec.value_json) {
                    for (k, v) in obj {
                        if let Some(s) = v.as_str() {
                            map.insert(k, s.to_string());
                        }
                    }
                }
            }
        }
        (map, updated_iso)
    }

    fn format_prompt_item_json(
        spec: &PromptDefaultSpec,
        custom: Option<&str>,
        updated_iso: Option<&str>,
    ) -> String {
        let is_customized = custom.is_some();
        let effective = custom.unwrap_or(spec.default_content);
        let item_updated = if is_customized { updated_iso } else { None };
        format!(
            r#"{{"key":{},"name":{},"role":{},"description":{},"content":{},"default_content":{},"is_customized":{},"allow_empty":{},"updated_at":{}}}"#,
            json_string(spec.key),
            json_string(spec.name),
            json_string(spec.role),
            json_string(spec.description),
            json_string(effective),
            json_string(spec.default_content),
            is_customized,
            spec.allow_empty,
            json_opt_string(item_updated),
        )
    }

    pub(crate) async fn handle_console_list_prompts(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "system:settings:write").await {
            return resp;
        }
        let (overrides, updated_iso) = self.load_prompt_overrides().await;
        let rows: Vec<String> = DEFAULT_SYSTEM_PROMPTS
            .iter()
            .map(|spec| {
                Self::format_prompt_item_json(
                    spec,
                    overrides.get(spec.key).map(|s| s.as_str()),
                    updated_iso.as_deref(),
                )
            })
            .collect();
        HttpResponse::json(200, format!("[{}]", rows.join(",")))
    }

    pub(crate) async fn handle_console_update_prompt(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "system:settings:write").await {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let key = json.get_str("key").unwrap_or("").trim();
        let normalized = json.get_str("content").unwrap_or("").trim();
        let spec = match DEFAULT_SYSTEM_PROMPTS.iter().find(|s| s.key == key) {
            Some(s) => s,
            None => return HttpResponse::error(404, "SYSTEM_PROMPT_NOT_FOUND", "系统提示词配置不存在"),
        };
        if normalized.is_empty() && !spec.allow_empty {
            return HttpResponse::error(422, "SYSTEM_PROMPT_EMPTY", "该提示词不能为空");
        }
        let (mut overrides, _) = self.load_prompt_overrides().await;
        if normalized == spec.default_content.trim() {
            overrides.remove(spec.key);
        } else {
            overrides.insert(spec.key.to_string(), normalized.to_string());
        }
        let pairs: Vec<String> = overrides
            .iter()
            .map(|(k, v)| format!("{}:{}", json_string(k), json_string(v)))
            .collect();
        let json_body = format!("{{{}}}", pairs.join(","));
        let mut updated_iso = Some(format_unix_iso(unix_now_secs()));
        if let Some(ref pg) = self.pg {
            let actor_uid = principal.user_id.trim().parse::<i64>().ok();
            match console_pg::upsert_setting(pg, "system_prompts", &json_body, actor_uid).await {
                Ok(rec) => {
                    invalidate_system_prompts_cache();
                    if rec.updated_at > 0 {
                        updated_iso = Some(format_unix_iso(rec.updated_at));
                    }
                }
                Err(e) => return HttpResponse::error(400, "PROMPT_UPDATE_FAILED", &e),
            }
        }
        HttpResponse::json(
            200,
            Self::format_prompt_item_json(
                spec,
                overrides.get(spec.key).map(|s| s.as_str()),
                updated_iso.as_deref(),
            ),
        )
    }

    pub(crate) async fn handle_console_reset_prompt(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "system:settings:write").await {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let key = json.get_str("key").unwrap_or("").trim();
        let spec = match DEFAULT_SYSTEM_PROMPTS.iter().find(|s| s.key == key) {
            Some(s) => s,
            None => return HttpResponse::error(404, "SYSTEM_PROMPT_NOT_FOUND", "系统提示词配置不存在"),
        };
        let (mut overrides, _) = self.load_prompt_overrides().await;
        overrides.remove(spec.key);
        let pairs: Vec<String> = overrides
            .iter()
            .map(|(k, v)| format!("{}:{}", json_string(k), json_string(v)))
            .collect();
        let json_body = format!("{{{}}}", pairs.join(","));
        if let Some(ref pg) = self.pg {
            let actor_uid = principal.user_id.trim().parse::<i64>().ok();
            let _ = console_pg::upsert_setting(pg, "system_prompts", &json_body, actor_uid).await;
            invalidate_system_prompts_cache();
        }
        HttpResponse::json(200, Self::format_prompt_item_json(spec, None, None))
    }
}
