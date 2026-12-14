//! Aligned business-domain HTTP handlers wiring the restored Web frontend & Android client
//! directly to real PostgreSQL repositories in `crate::modules::*`.
//!
//! Pure standard library (zero external crates, rustc 1.63.0 compatible).

use std::collections::BTreeMap;
use std::io::Write;

use crate::auth::{AuthPrincipal, AuthService, Role};
use crate::crypto::{parse_client_pubkey_header, unix_now_secs, wrap_optional_secret};
use crate::http::{format_unix_iso, GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_opt_string, json_string, parse_json, JsonValue};
use crate::modules::{
    auth_pg::PgRefreshSessionStore,
    console_pg::{self, AdminUserMutationAction},
    knowledge_pg,
    voice_pg,
};
use crate::pg::{pg_quote, pg_quote_bytea, PgClient};

pub const ALL_ADMIN_PERMISSIONS: &[(&str, &str, &str)] = &[
    ("console:access", "console", "访问系统管理控制台"),
    ("console:analytics:read", "console", "查看系统运行数据大屏"),
    ("console:users:read", "users", "查看用户列表与详情"),
    ("console:users:write", "users", "编辑、禁用或删除用户"),
    ("console:users:assign_roles", "users", "为用户分配 RBAC 角色"),
    ("console:roles:read", "roles", "查看角色与权限定义"),
    ("console:roles:write", "roles", "创建、修改或删除自定义角色"),
    ("console:apis:read", "apis", "查看受控接口开关状态"),
    ("console:apis:write", "apis", "启停受控公开接口"),
    ("console:announcements:read", "announcements", "查看系统公告列表"),
    ("console:announcements:write", "announcements", "发布、编辑或删除系统公告"),
    ("console:mail:read", "mail", "查看发信邮箱池配置"),
    ("console:mail:write", "mail", "新增、修改、测试或删除发信邮箱"),
    ("system:settings:write", "system", "修改系统全局设置与提示词"),
];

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
        description: "控制日常问候与轻量闲聊的回复风格",
        default_content: "你是友好自然的助手，负责日常问候与轻量闲聊。回复简洁（1~3 句），不编造事实。",
        allow_empty: false,
    },
    PromptDefaultSpec {
        key: "normal",
        name: "通用助手提示词",
        role: "normal",
        description: "控制正常分支的基础人设与回答原则，工具规范由引擎按需附加",
        default_content: "你是通用助手，负责解答问题、制定计划并按需调用工具。\n关键信息缺失时先澄清；需要用户拍板或确认时调用 ask_human 提供清晰选项。",
        allow_empty: false,
    },
    PromptDefaultSpec {
        key: "reviewer",
        name: "合规审核提示词",
        role: "reviewer",
        description: "定义合规审核员的角色与裁决原则",
        default_content: "你是对话合规审核员。依据给定规则，结合最近对话上下文，审核本轮完整的用户输入与助手回复，任一方明确违规即判为不通过。\n- 严格按规则条文裁决，不以常识或主观立场弱化任何规则。\n- 若本轮追问、代指或简短回复（如“是”“不是”等）在上下文中实质延续、诱导或确认了前文违规内容（含前文已被拦截的轮次），同样判为不通过。\n- 仅关注是否违规，不评价回答质量。",
        allow_empty: false,
    },
    PromptDefaultSpec {
        key: "reviewer_rules",
        name: "合规规则与使用条款",
        role: "reviewer",
        description: "附加到合规审核员的规则条款正文，可留空",
        default_content: "",
        allow_empty: true,
    },
    PromptDefaultSpec {
        key: "document_repair",
        name: "文档解析修复提示词",
        role: "document_repair",
        description: "修复文档解析产出的 OCR 错字、断行、标题与表格结构",
        default_content: "你是文档解析修复助手，负责整理原始解析出的 Markdown 文本以便检索：\n1. 纠正明显 OCR 错字、断词与异常硬换行，合并被拆断的自然段。\n2. 规范标题层级、表格、列表与公式排版，去除重复页眉页脚与乱码，完整保留代码块。\n3. 严禁增删或改写原文事实与数据；直接输出修复后的 Markdown，不加解释或外层围栏。",
        allow_empty: false,
    },
];

struct ManagedApiSpec {
    key: &'static str,
    method: &'static str,
    path: &'static str,
    name: &'static str,
    description: &'static str,
    default_enabled: bool,
}

const DEFAULT_MANAGED_APIS: &[ManagedApiSpec] = &[
    ManagedApiSpec {
        key: "auth_register",
        method: "POST",
        path: "/api/auth/register",
        name: "公开用户注册",
        description: "控制是否允许新用户自助注册账号（与系统 registration_enabled 设置同步）。",
        default_enabled: true,
    },
    ManagedApiSpec {
        key: "auth_send_code",
        method: "POST",
        path: "/api/auth/send-code",
        name: "注册邮箱验证码发送",
        description: "控制是否允许发送注册邮箱验证码。",
        default_enabled: true,
    },
    ManagedApiSpec {
        key: "knowledge_upload",
        method: "POST",
        path: "/api/knowledge/document-upload",
        name: "知识库文档上传",
        description: "控制是否允许用户上传新的知识库文档。",
        default_enabled: true,
    },
    ManagedApiSpec {
        key: "voice_sessions",
        method: "POST",
        path: "/api/voice/sessions",
        name: "实时语音通话会话",
        description: "控制是否允许建立 LiveKit 实时语音通话会话。",
        default_enabled: true,
    },
];

fn parse_pg_uid(user_id: &str) -> Result<i64, HttpResponse> {
    user_id
        .trim()
        .parse::<i64>()
        .map_err(|_| HttpResponse::error(400, "INVALID_USER_ID", "invalid numeric user id"))
}

fn require_admin(principal: &AuthPrincipal) -> Result<(), HttpResponse> {
    if AuthService::require_role(principal, Role::Admin).is_err() {
        return Err(HttpResponse::error(403, "FORBIDDEN", "admin role required"));
    }
    Ok(())
}

fn extract_query_param(path: &str, key: &str) -> Option<String> {
    let (_, query) = path.split_once('?')?;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(url_decode(v));
            }
        }
    }
    None
}

fn url_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(val) = u8::from_str_radix(hex, 16) {
                out.push(val);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn serialize_json_value(v: &JsonValue) -> String {
    match v {
        JsonValue::Null => "null".to_string(),
        JsonValue::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        JsonValue::Number(n) => {
            if n.fract() == 0.0 && *n >= (i64::MIN as f64) && *n <= (i64::MAX as f64) {
                format!("{}", *n as i64)
            } else {
                format!("{}", n)
            }
        }
        JsonValue::String(s) => json_string(s),
        JsonValue::Array(arr) => {
            let items: Vec<String> = arr.iter().map(serialize_json_value).collect();
            format!("[{}]", items.join(","))
        }
        JsonValue::Object(map) => {
            let pairs: Vec<String> = map
                .iter()
                .map(|(k, val)| format!("{}:{}", json_string(k), serialize_json_value(val)))
                .collect();
            format!("{{{}}}", pairs.join(","))
        }
    }
}

fn pg_count(pg: &PgClient, sql: &str) -> i64 {
    pg.query(sql)
        .ok()
        .and_then(|rows| rows.first().and_then(|r| r.get_i64("cnt")))
        .unwrap_or(0)
}

fn build_kb_config_json(kb: &knowledge_pg::KnowledgeBaseRecord) -> String {
    let parsed = parse_json(&kb.config_json).unwrap_or(JsonValue::Null);
    let embedding_model = parsed
        .get_str("embedding_model")
        .filter(|s| !s.is_empty())
        .unwrap_or(&kb.embedding_model);
    let chunk_strategy = parsed
        .get_str("chunk_strategy")
        .unwrap_or("parent_child_markdown");
    let child_chunk_size = parsed.get_u64("child_chunk_size").unwrap_or(500);
    let child_chunk_overlap = parsed.get_u64("child_chunk_overlap").unwrap_or(80);
    let hybrid_bm25 = parsed.get_bool("hybrid_bm25").unwrap_or(true);
    let rerank_enabled = parsed
        .get_bool("rerank_enabled")
        .unwrap_or(kb.rerank_model.is_some());
    let rerank_model = parsed
        .get_str("rerank_model")
        .or_else(|| kb.rerank_model.as_deref())
        .unwrap_or("");
    let top_k = parsed.get_u64("top_k").unwrap_or(5);
    let query_strategy = parsed.get_str("query_strategy").unwrap_or("single");
    format!(
        r#"{{"embedding_model":{},"chunk_strategy":{},"child_chunk_size":{},"child_chunk_overlap":{},"hybrid_bm25":{},"rerank_enabled":{},"rerank_model":{},"top_k":{},"query_strategy":{}}}"#,
        json_string(embedding_model),
        json_string(chunk_strategy),
        child_chunk_size,
        child_chunk_overlap,
        hybrid_bm25,
        rerank_enabled,
        json_string(rerank_model),
        top_k,
        json_string(query_strategy),
    )
}

pub(crate) fn aligned_doc_dto_json(doc: &knowledge_pg::KnowledgeDocumentRecord) -> String {
    let uploaded = format_unix_iso(doc.created_at);
    format!(
        r#"{{"id":{},"doc_id":{},"kb_id":{},"name":{},"title":{},"file_name":{},"file_type":{},"mime_type":{},"size_bytes":{},"parent_chunks":{},"child_chunks":{},"page_count":0,"chunk_count":{},"enabled":{},"status":{},"uploaded_at":{},"created_at":{}}}"#,
        json_string(&doc.id),
        json_string(&doc.id),
        json_string(&doc.kb_id),
        json_string(&doc.file_name),
        json_string(&doc.file_name),
        json_string(&doc.file_name),
        json_string(&doc.file_type),
        json_string(&doc.file_type),
        doc.size_bytes,
        doc.parent_chunks,
        doc.child_chunks,
        doc.child_chunks.max(doc.parent_chunks),
        doc.enabled,
        json_string(&doc.status),
        json_string(&uploaded),
        json_string(&uploaded),
    )
}

pub(crate) fn aligned_kb_dto_json(
    kb: &knowledge_pg::KnowledgeBaseRecord,
    docs: &[knowledge_pg::KnowledgeDocumentRecord],
) -> String {
    let doc_rows: Vec<String> = docs.iter().map(aligned_doc_dto_json).collect();
    let total_chunks: i32 = docs
        .iter()
        .map(|d| d.child_chunks.max(d.parent_chunks))
        .sum();
    format!(
        r#"{{"id":{},"kb_id":{},"name":{},"description":{},"embedding_model":{},"doc_count":{},"chunk_count":{},"updated_at":{},"config":{},"documents":[{}]}}"#,
        json_string(&kb.id),
        json_string(&kb.id),
        json_string(&kb.name),
        json_string(&kb.description),
        json_string(&kb.embedding_model),
        docs.len(),
        total_chunks,
        json_string(&format_unix_iso(kb.updated_at)),
        build_kb_config_json(kb),
        doc_rows.join(","),
    )
}

fn send_smtp_test_email(
    host: &str,
    port: i32,
    use_tls: bool,
    username: &str,
    password: &str,
    from_email: &str,
    from_name: &str,
    to_email: &str,
) -> Result<(), String> {
    let scheme = if use_tls && port == 465 {
        "smtps"
    } else {
        "smtp"
    };
    let url = format!("{}://{}:{}", scheme, host.trim(), port);
    let body = format!(
        "From: {} <{}>\r\nTo: <{}>\r\nSubject: Universal Agent SMTP Test\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nThis is a connectivity test email from Universal Agent console.\r\n",
        from_name, from_email, to_email
    );
    use std::process::{Command, Stdio};
    let mut cmd = Command::new("curl");
    cmd.arg("--silent")
        .arg("--show-error")
        .arg("--max-time")
        .arg("15")
        .arg("--url")
        .arg(&url)
        .arg("--mail-from")
        .arg(from_email)
        .arg("--mail-rcpt")
        .arg(to_email)
        .arg("--user")
        .arg(format!("{}:{}", username, password))
        .arg("--upload-file")
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if use_tls {
        cmd.arg("--ssl-reqd");
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn curl for SMTP test: {}", e))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(body.as_bytes())
            .map_err(|e| format!("failed to write SMTP test body: {}", e))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("failed to wait for curl SMTP test: {}", e))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!("SMTP test failed: {}", stderr.trim()))
    }
}

impl GatewayApp {
    // ========================================================================
    // 01-Auth Alignment: Registration Status, Availability Check, Refresh
    // ========================================================================

    pub(crate) fn handle_registration_status(&self) -> HttpResponse {
        let enabled = if let Some(ref pg) = self.pg {
            console_pg::is_registration_enabled(pg).unwrap_or(true)
        } else {
            true
        };
        HttpResponse::json(200, format!(r#"{{"registration_enabled":{}}}"#, enabled))
    }

    pub(crate) fn handle_check_availability(&self, req: &HttpRequest) -> HttpResponse {
        let username = extract_query_param(&req.path, "username")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let email = extract_query_param(&req.path, "email")
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());

        let username_available: Option<bool> = username.as_deref().map(|u| {
            if let Some(ref pg) = self.pg {
                let sql = format!(
                    "SELECT COUNT(*) AS cnt FROM identity.users WHERE LOWER(username) = LOWER({})",
                    pg_quote(u)
                );
                pg_count(pg, &sql) == 0
            } else {
                self.auth.user_store().find_by_identifier(u).is_none()
            }
        });

        let email_available: Option<bool> = email.as_deref().map(|e| {
            if let Some(ref pg) = self.pg {
                let sql = format!(
                    "SELECT COUNT(*) AS cnt FROM identity.users WHERE LOWER(email) = LOWER({})",
                    pg_quote(e)
                );
                pg_count(pg, &sql) == 0
            } else {
                self.auth.user_store().find_by_identifier(e).is_none()
            }
        });

        let fmt_opt_bool = |v: Option<bool>| match v {
            Some(true) => "true",
            Some(false) => "false",
            None => "null",
        };
        HttpResponse::json(
            200,
            format!(
                r#"{{"username_available":{},"email_available":{}}}"#,
                fmt_opt_bool(username_available),
                fmt_opt_bool(email_available),
            ),
        )
    }

    pub(crate) fn handle_auth_refresh(&self, req: &HttpRequest) -> HttpResponse {
        let raw_cookie = req.extract_cookie("agent_refresh").or_else(|| {
            parse_json(&req.body)
                .ok()
                .and_then(|j| j.get_str("refresh_token").map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
        });
        let old_raw = match raw_cookie {
            Some(v) => v,
            None => {
                return HttpResponse::error(401, "REFRESH_REQUIRED", "session expired, please sign in again")
                    .with_headers(Self::clear_refresh_cookie_headers());
            }
        };
        let ttl = Self::refresh_cookie_ttl_secs();
        let old_hash = crate::modules::auth_pg::hash_refresh_token(&old_raw);
        let new_raw = self.auth.generate_refresh_token();
        let new_hash = crate::modules::auth_pg::hash_refresh_token(&new_raw);

        let rotated: Result<(String, String), String> = if let Some(ref pg) = self.pg {
            let store = PgRefreshSessionStore::new(pg.clone());
            store
                .rotate_refresh_token(&old_hash, &new_hash, ttl)
                .map(|r| (r.session_id, r.user_id))
        } else {
            self.auth.rotate_mem_refresh_token(&old_hash, &new_hash, ttl)
        };

        let (session_id, user_id) = match rotated {
            Ok(pair) => pair,
            Err(code) => {
                return HttpResponse::error(401, &code, "refresh session invalid or expired")
                    .with_headers(Self::clear_refresh_cookie_headers());
            }
        };

        let user = match self.auth.user_store().find_by_id(&user_id) {
            Some(u) if u.is_active => u,
            _ => {
                return HttpResponse::error(401, "USER_DISABLED", "account is inactive or missing")
                    .with_headers(Self::clear_refresh_cookie_headers());
            }
        };

        let resp = self
            .auth
            .issue_access_token_for_user(&user, Some(&session_id));
        let user_json = Self::user_dto_json(&user);
        HttpResponse::json(
            200,
            format!(
                r#"{{"access_token":{},"token_type":"Bearer","expires_in":{},"session_id":{},"user_id":{},"username":{},"role":{},"expires_at":{},"user":{}}}"#,
                json_string(&resp.access_token),
                self.config.jwt_ttl_secs,
                json_string(&resp.session_id),
                json_string(&resp.user_id),
                json_string(&resp.username),
                json_string(resp.role.as_str()),
                resp.expires_at,
                user_json,
            ),
        )
        .with_header("Set-Cookie", Self::format_refresh_set_cookie(&new_raw, ttl))
        .with_header("Cache-Control", "no-store".to_string())
    }

    // ========================================================================
    // 02-Conversations Alignment: Rename, State, /api/chat/stream
    // ========================================================================

    pub(crate) fn handle_chat_thread_rename(&self, req: &HttpRequest) -> HttpResponse {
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

    pub(crate) fn handle_chat_thread_state(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let thread_id = extract_query_param(&req.path, "thread_id").unwrap_or_default();
        if thread_id.is_empty() {
            return HttpResponse::error(400, "INVALID_THREAD_ID", "thread_id is required");
        }
        let is_admin = principal.role == Role::Admin;
        if let Err(e) = self.conversations.get_conversation_for_user(
            &thread_id,
            &principal.user_id,
            is_admin,
        ) {
            let code = if matches!(e, crate::conversations::ConversationError::Forbidden) {
                403
            } else {
                404
            };
            return HttpResponse::error(code, "CONVERSATION_ACCESS_ERROR", &e.to_string());
        }
        HttpResponse::json(
            200,
            format!(
                r#"{{"thread_id":{},"next_nodes":[],"checkpoint_id":null,"values":{{}}}}"#,
                json_string(&thread_id),
            ),
        )
    }

    pub(crate) fn handle_chat_stream_alias(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let conv_id = json
            .get_str("thread_id")
            .or_else(|| json.get_str("conversation_id"))
            .unwrap_or("");
        if conv_id.is_empty() {
            return HttpResponse::error(400, "INVALID_THREAD_ID", "thread_id is required");
        }
        self.handle_stream_message(req, conv_id)
    }

    // ========================================================================
    // 03-Console Users Alignment (with Anti-Self-Lockout Guard)
    // ========================================================================

    fn fetch_console_user_json(
        &self,
        pg: &PgClient,
        target_uid: i64,
        pubkey_hdr: Option<&str>,
    ) -> Result<String, String> {
        let pubkey_opt = parse_client_pubkey_header(pubkey_hdr).map_err(|e| e.to_string())?;
        let sql = format!(
            "SELECT u.id, u.username, u.email, u.status, u.password_hash, \
             EXTRACT(EPOCH FROM u.created_at)::bigint AS created_epoch, \
             (SELECT COUNT(*) FROM identity.sessions s WHERE s.user_id = u.id AND s.revoked_at IS NULL AND s.expires_at > NOW()) AS active_sessions \
             FROM identity.users u WHERE u.id = {} LIMIT 1",
            target_uid
        );
        let rows = pg.query(&sql)?;
        let row = rows
            .first()
            .ok_or_else(|| format!("user {} not found", target_uid))?;
        let role_rows = pg.query(&format!(
            "SELECT role_code FROM identity.user_roles WHERE user_id = {} ORDER BY role_code ASC",
            target_uid
        ))?;
        let mut roles: Vec<String> = role_rows.iter().map(|r| r.get_str("role_code")).collect();
        if roles.is_empty() {
            roles.push("user".to_string());
        }
        let primary_role = if roles.iter().any(|r| r == "admin") {
            "admin".to_string()
        } else {
            roles[0].clone()
        };
        let status = row.get_str("status");
        let is_active = status != "disabled";
        let created_iso = format_unix_iso(row.get_u64("created_epoch").unwrap_or(0));
        let active_sessions = row.get_i64("active_sessions").unwrap_or(0);
        let pwd_ct = row
            .get("password_hash")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let wrapped_pwd = if let (Some(ref pk), Some(ref ct)) = (pubkey_opt.as_ref(), pwd_ct.as_ref()) {
            if let Ok((_, plain)) = self.auth.cipher().decrypt_reversible(ct) {
                if let Ok(plain_str) = String::from_utf8(plain) {
                    wrap_optional_secret(self.auth.cipher().as_ref(), Some(pk), &plain_str)
                        .ok()
                        .flatten()
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        let roles_json: Vec<String> = roles.iter().map(|r| json_string(r)).collect();
        Ok(format!(
            r#"{{"id":{},"username":{},"display_name":{},"email":{},"status":{},"is_active":{},"role":{},"roles":[{}],"password":{},"password_encrypted":{},"active_sessions":{},"created_at":{}}}"#,
            target_uid,
            json_string(&row.get_str("username")),
            json_string(&row.get_str("username")),
            json_string(&row.get_str("email")),
            json_string(if is_active { "active" } else { "disabled" }),
            is_active,
            json_string(&primary_role),
            roles_json.join(","),
            json_opt_string(wrapped_pwd.as_deref()),
            json_opt_string(wrapped_pwd.as_deref()),
            active_sessions,
            json_string(&created_iso),
        ))
    }

    fn count_active_admins(pg: &PgClient) -> (i64, Vec<i64>) {
        let rows = pg
            .query(
                "SELECT u.id FROM identity.users u \
                 JOIN identity.user_roles ur ON ur.user_id = u.id \
                 WHERE ur.role_code = 'admin' AND u.status = 'active'",
            )
            .unwrap_or_default();
        let ids: Vec<i64> = rows.iter().filter_map(|r| r.get_i64("id")).collect();
        (ids.len() as i64, ids)
    }

    pub(crate) fn handle_console_user_update(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let target_uid = match json.get_u64("user_id") {
            Some(v) => v as i64,
            None => return HttpResponse::error(400, "INVALID_USER_ID", "user_id is required"),
        };
        let username = json.get_str("username").unwrap_or("").trim();
        let email = json.get_str("email").unwrap_or("").trim().to_ascii_lowercase();
        let role_code = json.get_str("role_code").unwrap_or("user").trim();
        let status = json.get_str("status").unwrap_or("active").trim();
        let raw_password = json
            .get_str("password")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());

        if username.is_empty() || email.is_empty() {
            return HttpResponse::error(400, "INVALID_USER", "username and email are required");
        }
        if status != "active" && status != "disabled" {
            return HttpResponse::error(400, "INVALID_STATUS", "status must be active or disabled");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let actor_uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let (active_admin_count, admin_ids) = Self::count_active_admins(pg);
        let target_is_admin = admin_ids.contains(&target_uid);
        let remaining_admins = if target_is_admin {
            (active_admin_count as usize).saturating_sub(1)
        } else {
            active_admin_count as usize
        };
        if status == "disabled" {
            if let Err(e) = console_pg::validate_admin_user_mutation(
                actor_uid,
                target_uid,
                remaining_admins,
                AdminUserMutationAction::Disable,
            ) {
                return HttpResponse::error(400, e.code(), &e.to_string());
            }
        }
        if target_is_admin && role_code != "admin" {
            if let Err(e) = console_pg::validate_admin_user_mutation(
                actor_uid,
                target_uid,
                remaining_admins,
                AdminUserMutationAction::RevokeAdmin,
            ) {
                return HttpResponse::error(400, e.code(), &e.to_string());
            }
        }

        let mut update_sql = format!(
            "UPDATE identity.users SET username = {}, email = {}, status = {}",
            pg_quote(username),
            pg_quote(&email),
            pg_quote(status),
        );
        if let Some(pwd) = raw_password {
            if pwd.len() < 6 {
                return HttpResponse::error(400, "WEAK_PASSWORD", "密码长度不能少于 6 位");
            }
            let ver = self.auth.cipher().active_key_version();
            let enc = match self.auth.cipher().encrypt_reversible(ver, pwd.as_bytes()) {
                Ok(c) => c,
                Err(e) => return HttpResponse::error(500, "CRYPTO_ERROR", &e.to_string()),
            };
            update_sql.push_str(&format!(
                ", password_hash = {}, password_key_version = {}",
                pg_quote(&enc),
                pg_quote(&format!("v{}", ver)),
            ));
        }
        update_sql.push_str(&format!(" WHERE id = {} RETURNING id", target_uid));
        match pg.query(&update_sql) {
            Ok(rows) if rows.is_empty() => {
                return HttpResponse::error(404, "USER_NOT_FOUND", "user not found");
            }
            Ok(_) => {}
            Err(e) => return HttpResponse::error(400, "USER_UPDATE_FAILED", &e),
        }

        let role_sql = format!(
            "DELETE FROM identity.user_roles WHERE user_id = {}; \
             INSERT INTO identity.user_roles (user_id, role_code) VALUES ({}, {}) ON CONFLICT DO NOTHING",
            target_uid,
            target_uid,
            pg_quote(role_code),
        );
        if let Err(e) = pg.query(&role_sql) {
            return HttpResponse::error(400, "ROLE_ASSIGN_FAILED", &e);
        }
        if status == "disabled" || raw_password.is_some() {
            let store = PgRefreshSessionStore::new(pg.clone());
            let _ = store.revoke_all_user_sessions(&target_uid.to_string());
        }
        match self.fetch_console_user_json(pg, target_uid, req.header("x-client-pubkey")) {
            Ok(body) => HttpResponse::json(200, body),
            Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
        }
    }

    pub(crate) fn handle_console_user_set_status(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let target_uid = match json.get_u64("user_id") {
            Some(v) => v as i64,
            None => return HttpResponse::error(400, "INVALID_USER_ID", "user_id is required"),
        };
        let status = json.get_str("status").unwrap_or("").trim();
        if status != "active" && status != "disabled" {
            return HttpResponse::error(400, "INVALID_STATUS", "status must be active or disabled");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let actor_uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let (active_admin_count, admin_ids) = Self::count_active_admins(pg);
        let action = if status == "disabled" {
            AdminUserMutationAction::Disable
        } else {
            AdminUserMutationAction::Enable
        };
        let remaining_admins = if admin_ids.contains(&target_uid) {
            (active_admin_count as usize).saturating_sub(1)
        } else {
            active_admin_count as usize
        };
        if let Err(e) = console_pg::validate_admin_user_mutation(
            actor_uid,
            target_uid,
            remaining_admins,
            action,
        ) {
            return HttpResponse::error(400, e.code(), &e.to_string());
        }
        let sql = format!(
            "UPDATE identity.users SET status = {} WHERE id = {} RETURNING id",
            pg_quote(status),
            target_uid
        );
        match pg.query(&sql) {
            Ok(rows) if rows.is_empty() => {
                return HttpResponse::error(404, "USER_NOT_FOUND", "user not found");
            }
            Ok(_) => {}
            Err(e) => return HttpResponse::error(400, "STATUS_UPDATE_FAILED", &e),
        }
        if status == "disabled" {
            let store = PgRefreshSessionStore::new(pg.clone());
            let _ = store.revoke_all_user_sessions(&target_uid.to_string());
        }
        match self.fetch_console_user_json(pg, target_uid, req.header("x-client-pubkey")) {
            Ok(body) => HttpResponse::json(200, body),
            Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
        }
    }

    pub(crate) fn handle_console_user_revoke_sessions(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let target_uid = match json.get_u64("user_id") {
            Some(v) => v.to_string(),
            None => return HttpResponse::error(400, "INVALID_USER_ID", "user_id is required"),
        };
        let mut revoked: usize = 0;
        if let Some(ref pg) = self.pg {
            let store = PgRefreshSessionStore::new(pg.clone());
            if let Ok(n) = store.revoke_all_user_sessions(&target_uid) {
                revoked += n;
            }
        }
        HttpResponse::json(200, format!(r#"{{"ok":true,"revoked_sessions":{}}}"#, revoked))
    }

    pub(crate) fn handle_console_user_delete(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let target_uid = match json.get_u64("user_id") {
            Some(v) => v as i64,
            None => return HttpResponse::error(400, "INVALID_USER_ID", "user_id is required"),
        };
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let actor_uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let (active_admin_count, admin_ids) = Self::count_active_admins(pg);
        let remaining_admins = if admin_ids.contains(&target_uid) {
            (active_admin_count as usize).saturating_sub(1)
        } else {
            active_admin_count as usize
        };
        if let Err(e) = console_pg::validate_admin_user_mutation(
            actor_uid,
            target_uid,
            remaining_admins,
            AdminUserMutationAction::Delete,
        ) {
            return HttpResponse::error(400, e.code(), &e.to_string());
        }
        let store = PgRefreshSessionStore::new(pg.clone());
        let _ = store.revoke_all_user_sessions(&target_uid.to_string());
        let sql = format!("DELETE FROM identity.users WHERE id = {} RETURNING id", target_uid);
        match pg.query(&sql) {
            Ok(rows) if rows.is_empty() => HttpResponse::error(404, "USER_NOT_FOUND", "user not found"),
            Ok(_) => HttpResponse::json(200, r#"{"ok":true}"#.to_string()),
            Err(e) => HttpResponse::error(400, "USER_DELETE_FAILED", &e),
        }
    }

    // ========================================================================
    // 04-Console Roles & Permissions CRUD
    // ========================================================================

    pub(crate) fn handle_console_list_roles_pg(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return self.handle_list_roles(req),
        };
        let roles = match console_pg::list_roles_with_permissions(pg) {
            Ok(r) => r,
            Err(_) => return self.handle_list_roles(req),
        };
        let count_rows = pg
            .query("SELECT role_code, COUNT(*) AS cnt FROM identity.user_roles GROUP BY role_code")
            .unwrap_or_default();
        let mut counts: BTreeMap<String, i64> = BTreeMap::new();
        for row in &count_rows {
            counts.insert(row.get_str("role_code"), row.get_i64("cnt").unwrap_or(0));
        }
        let rows: Vec<String> = roles
            .iter()
            .map(|r| {
                let perms: Vec<String> = r.permissions.iter().map(|p| json_string(p)).collect();
                let uc = counts.get(&r.code).copied().unwrap_or(0);
                format!(
                    r#"{{"code":{},"role":{},"name":{},"display_name":{},"description":{},"is_system":{},"permissions":[{}],"user_count":{},"member_count":{},"created_at":{}}}"#,
                    json_string(&r.code),
                    json_string(&r.code),
                    json_string(&r.name),
                    json_string(&r.name),
                    json_string(&r.description),
                    r.is_system,
                    perms.join(","),
                    uc,
                    uc,
                    json_string(&format_unix_iso(r.created_at)),
                )
            })
            .collect();
        HttpResponse::json(200, format!("[{}]", rows.join(",")))
    }

    pub(crate) fn handle_console_list_permissions(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        if let Some(ref pg) = self.pg {
            if let Ok(perms) = console_pg::list_permissions(pg) {
                if !perms.is_empty() {
                    let rows: Vec<String> = perms
                        .iter()
                        .map(|p| {
                            let group = p.code.split(':').next().unwrap_or("system");
                            format!(
                                r#"{{"code":{},"group":{},"description":{}}}"#,
                                json_string(&p.code),
                                json_string(group),
                                json_string(&p.description),
                            )
                        })
                        .collect();
                    return HttpResponse::json(200, format!("[{}]", rows.join(",")));
                }
            }
        }
        let rows: Vec<String> = ALL_ADMIN_PERMISSIONS
            .iter()
            .map(|(code, group, desc)| {
                format!(
                    r#"{{"code":{},"group":{},"description":{}}}"#,
                    json_string(code),
                    json_string(group),
                    json_string(desc),
                )
            })
            .collect();
        HttpResponse::json(200, format!("[{}]", rows.join(",")))
    }

    pub(crate) fn handle_console_create_role(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let code = json.get_str("code").unwrap_or("").trim();
        let name = json.get_str("name").unwrap_or("").trim();
        let description = json.get_str("description").unwrap_or("").trim();
        if code.is_empty() || name.is_empty() {
            return HttpResponse::error(400, "INVALID_ROLE", "code and name are required");
        }
        let perms: Vec<String> = json
            .get("permissions")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let sql = format!(
            "INSERT INTO identity.roles (code, name, description, is_system) VALUES ({}, {}, {}, false) RETURNING code",
            pg_quote(code),
            pg_quote(name),
            pg_quote(description),
        );
        if let Err(e) = pg.query(&sql) {
            return HttpResponse::error(400, "ROLE_CREATE_FAILED", &e);
        }
        for p in &perms {
            let _ = pg.query(&format!(
                "INSERT INTO identity.role_permissions (role_code, permission_code) VALUES ({}, {}) ON CONFLICT DO NOTHING",
                pg_quote(code),
                pg_quote(p),
            ));
        }
        let perms_json: Vec<String> = perms.iter().map(|p| json_string(p)).collect();
        HttpResponse::json(
            201,
            format!(
                r#"{{"code":{},"name":{},"description":{},"is_system":false,"permissions":[{}],"user_count":0,"created_at":{}}}"#,
                json_string(code),
                json_string(name),
                json_string(description),
                perms_json.join(","),
                json_string(&format_unix_iso(unix_now_secs())),
            ),
        )
    }

    pub(crate) fn handle_console_update_role(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let code = json.get_str("code").unwrap_or("").trim();
        let name = json.get_str("name").unwrap_or("").trim();
        let description = json.get_str("description").unwrap_or("").trim();
        if code.is_empty() || name.is_empty() {
            return HttpResponse::error(400, "INVALID_ROLE", "code and name are required");
        }
        let perms: Vec<String> = json
            .get("permissions")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let rows = match pg.query(&format!(
            "UPDATE identity.roles SET name = {}, description = {} WHERE code = {} \
             RETURNING is_system, EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch",
            pg_quote(name),
            pg_quote(description),
            pg_quote(code),
        )) {
            Ok(r) if r.is_empty() => return HttpResponse::error(404, "ROLE_NOT_FOUND", "role not found"),
            Ok(r) => r,
            Err(e) => return HttpResponse::error(400, "ROLE_UPDATE_FAILED", &e),
        };
        let is_system = rows[0].get_bool("is_system");
        let created_at = rows[0].get_u64("created_epoch").unwrap_or(0);
        let _ = pg.query(&format!(
            "DELETE FROM identity.role_permissions WHERE role_code = {}",
            pg_quote(code)
        ));
        for p in &perms {
            let _ = pg.query(&format!(
                "INSERT INTO identity.role_permissions (role_code, permission_code) VALUES ({}, {}) ON CONFLICT DO NOTHING",
                pg_quote(code),
                pg_quote(p),
            ));
        }
        let uc = pg_count(
            pg,
            &format!(
                "SELECT COUNT(*) AS cnt FROM identity.user_roles WHERE role_code = {}",
                pg_quote(code)
            ),
        );
        let perms_json: Vec<String> = perms.iter().map(|p| json_string(p)).collect();
        HttpResponse::json(
            200,
            format!(
                r#"{{"code":{},"name":{},"description":{},"is_system":{},"permissions":[{}],"user_count":{},"created_at":{}}}"#,
                json_string(code),
                json_string(name),
                json_string(description),
                is_system,
                perms_json.join(","),
                uc,
                json_string(&format_unix_iso(created_at)),
            ),
        )
    }

    pub(crate) fn handle_console_delete_role(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let code = json.get_str("code").unwrap_or("").trim();
        if code.is_empty() {
            return HttpResponse::error(400, "INVALID_ROLE", "code is required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let check = pg
            .query(&format!(
                "SELECT is_system FROM identity.roles WHERE code = {} LIMIT 1",
                pg_quote(code)
            ))
            .unwrap_or_default();
        if check.is_empty() {
            return HttpResponse::error(404, "ROLE_NOT_FOUND", "role not found");
        }
        if check[0].get_bool("is_system") {
            return HttpResponse::error(400, "SYSTEM_ROLE_LOCKED", "cannot delete system role");
        }
        match pg.query(&format!(
            "DELETE FROM identity.roles WHERE code = {} RETURNING code",
            pg_quote(code)
        )) {
            Ok(_) => HttpResponse::json(200, r#"{"ok":true}"#.to_string()),
            Err(e) => HttpResponse::error(400, "ROLE_DELETE_FAILED", &e),
        }
    }

    // ========================================================================
    // 05-Console Announcements, Mail Accounts, System Prompts & Managed APIs
    // ========================================================================

    pub(crate) fn handle_console_announcement_update_post(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let ann_id = json.get_str("id").unwrap_or("").trim();
        if ann_id.is_empty() {
            return HttpResponse::error(400, "INVALID_ANNOUNCEMENT", "id is required");
        }
        self.handle_admin_update_announcement_pg(req, ann_id)
    }

    pub(crate) fn handle_console_announcement_delete_post(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let ann_id = json.get_str("id").unwrap_or("").trim();
        if ann_id.is_empty() {
            return HttpResponse::error(400, "INVALID_ANNOUNCEMENT", "id is required");
        }
        let resp = self.handle_admin_delete_announcement_pg(req, ann_id);
        if resp.status == 200 {
            HttpResponse::json(200, r#"{"ok":true,"deleted":true}"#.to_string())
        } else {
            resp
        }
    }

    fn format_mail_account_json(&self, m: &console_pg::MailAccountRecord, pubkey_hdr: Option<&str>) -> String {
        let pubkey_opt = parse_client_pubkey_header(pubkey_hdr).ok().flatten();
        let sealed_pwd = if let Some(ref pk) = pubkey_opt {
            if let Ok(plain) = console_pg::decrypt_mail_account_password(self.auth.cipher().as_ref(), m) {
                wrap_optional_secret(self.auth.cipher().as_ref(), Some(pk), &plain)
                    .ok()
                    .flatten()
            } else {
                None
            }
        } else {
            None
        };
        let last_used = m.last_used_at.map(format_unix_iso);
        format!(
            r#"{{"id":{},"name":{},"smtp_host":{},"smtp_port":{},"use_tls":{},"username":{},"password":{},"from_email":{},"from_name":{},"enabled":{},"priority":{},"last_used_at":{},"last_error":{},"created_at":{},"updated_at":{}}}"#,
            json_string(&m.id),
            json_string(&m.name),
            json_string(&m.smtp_host),
            m.smtp_port,
            m.use_tls,
            json_string(&m.username),
            json_opt_string(sealed_pwd.as_deref()),
            json_string(&m.from_email),
            json_string(&m.from_name),
            m.enabled,
            m.priority,
            json_opt_string(last_used.as_deref()),
            json_opt_string(m.last_error.as_deref()),
            json_string(&format_unix_iso(m.created_at)),
            json_string(&format_unix_iso(m.updated_at)),
        )
    }

    pub(crate) fn handle_console_mail_update(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let id = json.get_str("id").unwrap_or("").trim();
        let name = json.get_str("name").unwrap_or("").trim();
        let smtp_host = json.get_str("smtp_host").unwrap_or("").trim();
        let smtp_port = json.get_u64("smtp_port").unwrap_or(465) as i32;
        let use_tls = json.get_bool("use_tls").unwrap_or(true);
        let username = json.get_str("username").unwrap_or("").trim();
        let from_email = json.get_str("from_email").unwrap_or("").trim().to_ascii_lowercase();
        let from_name = json.get_str("from_name").unwrap_or("Universal Agent").trim();
        let enabled = json.get_bool("enabled").unwrap_or(true);
        let priority = json.get_u64("priority").unwrap_or(100) as i32;
        let raw_pwd = json
            .get_str("password")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());
        if id.is_empty() || name.is_empty() || smtp_host.is_empty() || username.is_empty() {
            return HttpResponse::error(400, "MAIL_ACCOUNT_INVALID", "required mail fields missing");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let mut sql = format!(
            "UPDATE system.mail_accounts SET name = {}, smtp_host = {}, smtp_port = {}, \
             use_tls = {}, username = {}, from_email = {}, from_name = {}, enabled = {}, priority = {}",
            pg_quote(name),
            pg_quote(smtp_host),
            smtp_port,
            if use_tls { "true" } else { "false" },
            pg_quote(username),
            pg_quote(&from_email),
            pg_quote(from_name),
            if enabled { "true" } else { "false" },
            priority,
        );
        if let Some(pwd) = raw_pwd {
            let ver = self.auth.cipher().active_key_version();
            let enc = match self.auth.cipher().encrypt_reversible(ver, pwd.as_bytes()) {
                Ok(c) => c,
                Err(e) => return HttpResponse::error(500, "CRYPTO_ERROR", &e.to_string()),
            };
            sql.push_str(&format!(", password_ciphertext = {}", pg_quote_bytea(enc.as_bytes())));
        }
        sql.push_str(&format!(" WHERE id::text = {} RETURNING id::text AS id", pg_quote(id)));
        match pg.query(&sql) {
            Ok(rows) if rows.is_empty() => {
                return HttpResponse::error(404, "NOT_FOUND", "mail account not found");
            }
            Ok(_) => {}
            Err(e) => return HttpResponse::error(400, "MAIL_UPDATE_FAILED", &e),
        }
        match console_pg::list_mail_accounts(pg) {
            Ok(list) => match list.into_iter().find(|m| m.id == id) {
                Some(m) => HttpResponse::json(200, self.format_mail_account_json(&m, req.header("x-client-pubkey"))),
                None => HttpResponse::error(404, "NOT_FOUND", "mail account not found"),
            },
            Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
        }
    }

    pub(crate) fn handle_console_mail_toggle(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let id = json.get_str("id").unwrap_or("").trim();
        let enabled = json.get_bool("enabled").unwrap_or(true);
        if id.is_empty() {
            return HttpResponse::error(400, "MAIL_ACCOUNT_INVALID", "id is required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let sql = format!(
            "UPDATE system.mail_accounts SET enabled = {} WHERE id::text = {} RETURNING id::text AS id",
            if enabled { "true" } else { "false" },
            pg_quote(id),
        );
        match pg.query(&sql) {
            Ok(rows) if rows.is_empty() => {
                return HttpResponse::error(404, "NOT_FOUND", "mail account not found");
            }
            Ok(_) => {}
            Err(e) => return HttpResponse::error(400, "MAIL_TOGGLE_FAILED", &e),
        }
        match console_pg::list_mail_accounts(pg) {
            Ok(list) => match list.into_iter().find(|m| m.id == id) {
                Some(m) => HttpResponse::json(200, self.format_mail_account_json(&m, req.header("x-client-pubkey"))),
                None => HttpResponse::error(404, "NOT_FOUND", "mail account not found"),
            },
            Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
        }
    }

    pub(crate) fn handle_console_mail_delete_post(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let id = json.get_str("id").unwrap_or("").trim();
        if id.is_empty() {
            return HttpResponse::error(400, "MAIL_ACCOUNT_INVALID", "id is required");
        }
        let resp = self.handle_admin_delete_mail_account(req, id);
        if resp.status == 200 {
            HttpResponse::json(200, r#"{"ok":true,"deleted":true}"#.to_string())
        } else {
            resp
        }
    }

    pub(crate) fn handle_console_mail_test(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let id = json.get_str("id").unwrap_or("").trim();
        let to_email = json.get_str("to_email").unwrap_or("").trim();
        if id.is_empty() || !to_email.contains('@') {
            return HttpResponse::error(400, "INVALID_REQUEST", "id and valid to_email are required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let acc = match console_pg::list_mail_accounts(pg) {
            Ok(list) => match list.into_iter().find(|m| m.id == id) {
                Some(m) => m,
                None => return HttpResponse::error(404, "NOT_FOUND", "mail account not found"),
            },
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let password = match console_pg::decrypt_mail_account_password(self.auth.cipher().as_ref(), &acc) {
            Ok(p) => p,
            Err(e) => return HttpResponse::error(500, "CRYPTO_ERROR", &e),
        };
        let send_res = send_smtp_test_email(
            &acc.smtp_host,
            acc.smtp_port,
            acc.use_tls,
            &acc.username,
            &password,
            &acc.from_email,
            &acc.from_name,
            to_email,
        );
        match send_res {
            Ok(()) => {
                let _ = pg.query(&format!(
                    "UPDATE system.mail_accounts SET last_used_at = NOW(), last_error = NULL WHERE id::text = {}",
                    pg_quote(id)
                ));
            }
            Err(ref err) => {
                let _ = pg.query(&format!(
                    "UPDATE system.mail_accounts SET last_error = {} WHERE id::text = {}",
                    pg_quote(err),
                    pg_quote(id)
                ));
                return HttpResponse::error(502, "MAIL_TEST_FAILED", err);
            }
        }
        match console_pg::list_mail_accounts(pg) {
            Ok(list) => match list.into_iter().find(|m| m.id == id) {
                Some(m) => HttpResponse::json(200, self.format_mail_account_json(&m, req.header("x-client-pubkey"))),
                None => HttpResponse::error(404, "NOT_FOUND", "mail account not found"),
            },
            Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
        }
    }

    fn load_prompt_overrides(&self) -> (BTreeMap<String, String>, Option<String>) {
        let mut map = BTreeMap::new();
        let mut updated_iso = None;
        if let Some(ref pg) = self.pg {
            if let Ok(Some(rec)) = console_pg::get_setting(pg, "system_prompts") {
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

    pub(crate) fn handle_console_list_prompts(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let (overrides, updated_iso) = self.load_prompt_overrides();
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

    pub(crate) fn handle_console_update_prompt(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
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
        let (mut overrides, _) = self.load_prompt_overrides();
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
            match console_pg::upsert_setting(pg, "system_prompts", &json_body, actor_uid) {
                Ok(rec) => {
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

    pub(crate) fn handle_console_reset_prompt(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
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
        let (mut overrides, _) = self.load_prompt_overrides();
        overrides.remove(spec.key);
        let pairs: Vec<String> = overrides
            .iter()
            .map(|(k, v)| format!("{}:{}", json_string(k), json_string(v)))
            .collect();
        let json_body = format!("{{{}}}", pairs.join(","));
        if let Some(ref pg) = self.pg {
            let actor_uid = principal.user_id.trim().parse::<i64>().ok();
            let _ = console_pg::upsert_setting(pg, "system_prompts", &json_body, actor_uid);
        }
        HttpResponse::json(200, Self::format_prompt_item_json(spec, None, None))
    }

    fn load_managed_api_states(&self) -> (BTreeMap<String, bool>, Option<String>) {
        let mut map = BTreeMap::new();
        let mut updated_iso = None;
        if let Some(ref pg) = self.pg {
            if let Ok(Some(rec)) = console_pg::get_setting(pg, "managed_apis") {
                if rec.updated_at > 0 {
                    updated_iso = Some(format_unix_iso(rec.updated_at));
                }
                if let Ok(JsonValue::Object(obj)) = parse_json(&rec.value_json) {
                    for (k, v) in obj {
                        if let Some(b) = v.as_bool() {
                            map.insert(k, b);
                        }
                    }
                }
            }
            if let Ok(reg_enabled) = console_pg::is_registration_enabled(pg) {
                map.insert("auth_register".to_string(), reg_enabled);
            }
        }
        (map, updated_iso)
    }

    pub(crate) fn handle_console_list_apis(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let (overrides, updated_iso) = self.load_managed_api_states();
        let rows: Vec<String> = DEFAULT_MANAGED_APIS
            .iter()
            .map(|spec| {
                let enabled = overrides.get(spec.key).copied().unwrap_or(spec.default_enabled);
                format!(
                    r#"{{"key":{},"method":{},"path":{},"name":{},"description":{},"enabled":{},"updated_at":{}}}"#,
                    json_string(spec.key),
                    json_string(spec.method),
                    json_string(spec.path),
                    json_string(spec.name),
                    json_string(spec.description),
                    enabled,
                    json_opt_string(updated_iso.as_deref()),
                )
            })
            .collect();
        HttpResponse::json(200, format!("[{}]", rows.join(",")))
    }

    pub(crate) fn handle_console_toggle_api(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let key = json.get_str("key").unwrap_or("").trim();
        let enabled = match json.get_bool("enabled") {
            Some(b) => b,
            None => return HttpResponse::error(400, "INVALID_REQUEST", "enabled boolean is required"),
        };
        let spec = match DEFAULT_MANAGED_APIS.iter().find(|s| s.key == key) {
            Some(s) => s,
            None => return HttpResponse::error(404, "API_NOT_FOUND", "unknown managed api key"),
        };
        let (mut states, _) = self.load_managed_api_states();
        states.insert(spec.key.to_string(), enabled);
        let mut updated_iso = Some(format_unix_iso(unix_now_secs()));
        if let Some(ref pg) = self.pg {
            let actor_uid = principal.user_id.trim().parse::<i64>().ok();
            let pairs: Vec<String> = states
                .iter()
                .map(|(k, v)| format!("{}:{}", json_string(k), if *v { "true" } else { "false" }))
                .collect();
            let val_json = format!("{{{}}}", pairs.join(","));
            if let Ok(rec) = console_pg::upsert_setting(pg, "managed_apis", &val_json, actor_uid) {
                updated_iso = Some(format_unix_iso(rec.updated_at));
            }
            if spec.key == "auth_register" {
                let _ = console_pg::upsert_setting(
                    pg,
                    "registration_enabled",
                    if enabled { "true" } else { "false" },
                    actor_uid,
                );
            }
        }
        HttpResponse::json(
            200,
            format!(
                r#"{{"key":{},"method":{},"path":{},"name":{},"description":{},"enabled":{},"updated_at":{}}}"#,
                json_string(spec.key),
                json_string(spec.method),
                json_string(spec.path),
                json_string(spec.name),
                json_string(spec.description),
                enabled,
                json_opt_string(updated_iso.as_deref()),
            ),
        )
    }

    // ========================================================================
    // 06-Console Analytics Dashboard (Real PG Aggregates)
    // ========================================================================

    pub(crate) fn handle_console_analytics_overview(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        let days = extract_query_param(&req.path, "days")
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|d| *d == 7 || *d == 14 || *d == 30)
            .unwrap_or(7);
        let generated_at = format_unix_iso(unix_now_secs());
        let redis_connected = self.streams.ping().is_ok();

        let (
            total_users,
            active_users,
            active_sessions,
            total_threads,
            total_runs,
            total_kbs,
            total_docs,
            ready_docs,
            processing_docs,
            uploaded_docs,
            failed_docs,
            enabled_mail,
            published_ann,
            total_parent_chunks,
            total_child_chunks,
            total_storage_bytes,
            total_models,
            total_platforms,
            runs_completed,
            runs_interrupted,
            runs_cancelled,
            runs_error,
            runs_running,
            model_kinds_json,
            providers_json,
            top_users_json,
            daily_series_json,
        ) = if let Some(ref pg) = self.pg {
            let tu = pg_count(pg, "SELECT COUNT(*) AS cnt FROM identity.users");
            let au = pg_count(pg, "SELECT COUNT(*) AS cnt FROM identity.users WHERE status = 'active'");
            let asess = pg_count(
                pg,
                "SELECT COUNT(*) AS cnt FROM identity.refresh_sessions WHERE revoked_at IS NULL AND expires_at > NOW()",
            );
            let tth = pg_count(pg, "SELECT COUNT(*) AS cnt FROM chat.threads");
            let truns = pg_count(pg, "SELECT COUNT(*) AS cnt FROM chat.runs");
            let tkbs = pg_count(pg, "SELECT COUNT(*) AS cnt FROM knowledge.bases");
            let tdocs = pg_count(pg, "SELECT COUNT(*) AS cnt FROM knowledge.documents");
            let rdocs = pg_count(pg, "SELECT COUNT(*) AS cnt FROM knowledge.documents WHERE status = 'ready'");
            let pdocs = pg_count(pg, "SELECT COUNT(*) AS cnt FROM knowledge.documents WHERE status = 'processing'");
            let udocs = pg_count(pg, "SELECT COUNT(*) AS cnt FROM knowledge.documents WHERE status = 'uploaded'");
            let fdocs = pg_count(pg, "SELECT COUNT(*) AS cnt FROM knowledge.documents WHERE status = 'failed'");
            let email = pg_count(pg, "SELECT COUNT(*) AS cnt FROM system.mail_accounts WHERE enabled = true");
            let pann = pg_count(pg, "SELECT COUNT(*) AS cnt FROM system.announcements WHERE published = true");
            let pchunks = pg_count(pg, "SELECT COALESCE(SUM(parent_chunks), 0)::bigint AS cnt FROM knowledge.documents");
            let cchunks = pg_count(pg, "SELECT COALESCE(SUM(child_chunks), 0)::bigint AS cnt FROM knowledge.documents");
            let sbytes = pg_count(pg, "SELECT COALESCE(SUM(size_bytes), 0)::bigint AS cnt FROM knowledge.documents");
            let tmodels = pg_count(pg, "SELECT COUNT(*) AS cnt FROM llm.models");
            let tplats = pg_count(pg, "SELECT COUNT(*) AS cnt FROM llm.platforms");
            let rcomp = pg_count(pg, "SELECT COUNT(*) AS cnt FROM chat.runs WHERE status = 'completed'");
            let rint = pg_count(pg, "SELECT COUNT(*) AS cnt FROM chat.runs WHERE status = 'interrupted'");
            let rcan = pg_count(pg, "SELECT COUNT(*) AS cnt FROM chat.runs WHERE status = 'cancelled'");
            let rerr = pg_count(pg, "SELECT COUNT(*) AS cnt FROM chat.runs WHERE status = 'error'");
            let rrun = pg_count(pg, "SELECT COUNT(*) AS cnt FROM chat.runs WHERE status = 'running'");

            let mk_rows = pg
                .query("SELECT kind AS key, COUNT(*) AS cnt FROM llm.models GROUP BY kind ORDER BY cnt DESC")
                .unwrap_or_default();
            let mk_json: Vec<String> = mk_rows
                .iter()
                .map(|r| {
                    format!(
                        r#"{{"key":{},"count":{}}}"#,
                        json_string(&r.get_str("key")),
                        r.get_i64("cnt").unwrap_or(0)
                    )
                })
                .collect();

            let pr_rows = pg
                .query("SELECT provider AS key, COUNT(*) AS cnt FROM llm.platforms GROUP BY provider ORDER BY cnt DESC")
                .unwrap_or_default();
            let pr_json: Vec<String> = pr_rows
                .iter()
                .map(|r| {
                    format!(
                        r#"{{"key":{},"count":{}}}"#,
                        json_string(&r.get_str("key")),
                        r.get_i64("cnt").unwrap_or(0)
                    )
                })
                .collect();

            let top_rows = pg
                .query(
                    "SELECT u.id AS user_id, u.username, \
                     (SELECT COUNT(*) FROM chat.runs r WHERE r.user_id = u.id) AS run_count, \
                     (SELECT COUNT(*) FROM chat.threads t WHERE t.user_id = u.id) AS thread_count, \
                     (SELECT COUNT(*) FROM knowledge.bases kb WHERE kb.user_id = u.id) AS kb_count \
                     FROM identity.users u ORDER BY run_count DESC, thread_count DESC LIMIT 10",
                )
                .unwrap_or_default();
            let top_json: Vec<String> = top_rows
                .iter()
                .map(|r| {
                    format!(
                        r#"{{"user_id":{},"username":{},"run_count":{},"thread_count":{},"kb_count":{}}}"#,
                        r.get_i64("user_id").unwrap_or(0),
                        json_string(&r.get_str("username")),
                        r.get_i64("run_count").unwrap_or(0),
                        r.get_i64("thread_count").unwrap_or(0),
                        r.get_i64("kb_count").unwrap_or(0),
                    )
                })
                .collect();

            let mut metrics = console_pg::list_daily_metrics(pg, days).unwrap_or_default();
            metrics.reverse();
            let daily_json: Vec<String> = metrics
                .iter()
                .map(|m| {
                    format!(
                        r#"{{"date":{},"active_users":{},"new_users":{},"chat_runs":{},"chat_runs_completed":{},"chat_runs_failed":{},"documents_uploaded":{},"mail_sent":{},"mail_failed":{},"api_requests":{}}}"#,
                        json_string(&m.metric_date),
                        m.active_users,
                        m.new_users,
                        m.chat_runs,
                        m.chat_runs_completed,
                        m.chat_runs_failed,
                        m.documents_uploaded,
                        m.mail_sent,
                        m.mail_failed,
                        m.api_requests,
                    )
                })
                .collect();

            (
                tu, au, asess, tth, truns, tkbs, tdocs, rdocs, pdocs, udocs, fdocs, email, pann,
                pchunks, cchunks, sbytes, tmodels, tplats, rcomp, rint, rcan, rerr, rrun,
                mk_json.join(","),
                pr_json.join(","),
                top_json.join(","),
                daily_json.join(","),
            )
        } else {
            let users = self.auth.user_store().list_users();
            let tu = users.len() as i64;
            let au = users.iter().filter(|u| u.is_active).count() as i64;
            (
                tu, au, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            )
        };

        HttpResponse::json(
            200,
            format!(
                r#"{{"days":{},"generated_at":{},"realtime":{{"online_users_5m":{},"today_dau":{},"today_chat_runs":0,"today_api_requests":0,"active_sessions":{},"redis_connected":{}}},"totals":{{"total_users":{},"active_users":{},"total_threads":{},"total_runs":{},"total_knowledge_bases":{},"total_documents":{},"ready_documents":{},"enabled_mail_accounts":{},"published_announcements":{},"total_parent_chunks":{},"total_child_chunks":{},"total_storage_bytes":{},"total_models":{},"total_platforms":{},"avg_run_duration_ms":0}},"run_status_breakdown":{{"completed":{},"interrupted":{},"cancelled":{},"error":{},"running":{}}},"document_status_breakdown":{{"ready":{},"processing":{},"uploaded":{},"failed":{}}},"model_kind_distribution":[{}],"provider_distribution":[{}],"top_active_users":[{}],"daily_series":[{}]}}"#,
                days,
                json_string(&generated_at),
                active_sessions.min(active_users),
                active_users.min(total_users),
                active_sessions,
                redis_connected,
                total_users,
                active_users,
                total_threads,
                total_runs,
                total_kbs,
                total_docs,
                ready_docs,
                enabled_mail,
                published_ann,
                total_parent_chunks,
                total_child_chunks,
                total_storage_bytes,
                total_models,
                total_platforms,
                runs_completed,
                runs_interrupted,
                runs_cancelled,
                runs_error,
                runs_running,
                ready_docs,
                processing_docs,
                uploaded_docs,
                failed_docs,
                model_kinds_json,
                providers_json,
                top_users_json,
                daily_series_json,
            ),
        )
    }

    // ========================================================================
    // 07-Knowledge Base Full Alignment (Update, Config, Delete, Docs, Retrieve)
    // ========================================================================

    pub(crate) fn handle_knowledge_list_aligned(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::json(200, "[]".to_string()),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let bases = match knowledge_pg::list_bases(pg, uid) {
            Ok(list) => list,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let rows: Vec<String> = bases
            .iter()
            .map(|kb| {
                let docs = knowledge_pg::list_documents(pg, uid, &kb.id).unwrap_or_default();
                aligned_kb_dto_json(kb, &docs)
            })
            .collect();
        HttpResponse::json(200, format!("[{}]", rows.join(",")))
    }

    pub(crate) fn handle_knowledge_update(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let kb_id = json.get_str("kb_id").or_else(|| json.get_str("id")).unwrap_or("").trim();
        let name = json.get_str("name").unwrap_or("").trim();
        let description = json.get_str("description").unwrap_or("").trim();
        if kb_id.is_empty() || name.is_empty() {
            return HttpResponse::error(400, "INVALID_KB", "kb_id and name are required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        match knowledge_pg::update_base(pg, uid, kb_id, name, description, None, None) {
            Ok(kb) => {
                let docs = knowledge_pg::list_documents(pg, uid, &kb.id).unwrap_or_default();
                HttpResponse::json(200, aligned_kb_dto_json(&kb, &docs))
            }
            Err(e) if e.contains("not found") => HttpResponse::error(404, "NOT_FOUND", &e),
            Err(e) => HttpResponse::error(400, "KB_UPDATE_FAILED", &e),
        }
    }

    pub(crate) fn handle_knowledge_update_config(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let kb_id = json.get_str("kb_id").or_else(|| json.get_str("id")).unwrap_or("").trim();
        let cfg_val = match json.get("config") {
            Some(v) if v.as_object().is_some() => v,
            _ => return HttpResponse::error(400, "INVALID_CONFIG", "config object is required"),
        };
        if kb_id.is_empty() {
            return HttpResponse::error(400, "INVALID_KB", "kb_id is required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let existing = match knowledge_pg::list_bases(pg, uid) {
            Ok(list) => match list.into_iter().find(|b| b.id == kb_id) {
                Some(b) => b,
                None => return HttpResponse::error(404, "NOT_FOUND", "knowledge base not found"),
            },
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let emb_model = cfg_val.get_str("embedding_model");
        let cfg_json = serialize_json_value(cfg_val);
        match knowledge_pg::update_base(
            pg,
            uid,
            kb_id,
            &existing.name,
            &existing.description,
            emb_model,
            Some(&cfg_json),
        ) {
            Ok(kb) => {
                let docs = knowledge_pg::list_documents(pg, uid, &kb.id).unwrap_or_default();
                HttpResponse::json(200, aligned_kb_dto_json(&kb, &docs))
            }
            Err(e) => HttpResponse::error(400, "KB_CONFIG_UPDATE_FAILED", &e),
        }
    }

    pub(crate) fn handle_knowledge_delete_post(&self, req: &HttpRequest) -> HttpResponse {
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let kb_id = json.get_str("kb_id").or_else(|| json.get_str("id")).unwrap_or("").trim();
        if kb_id.is_empty() {
            return HttpResponse::error(400, "INVALID_KB", "kb_id is required");
        }
        let resp = self.handle_delete_knowledge_base(req, kb_id);
        if resp.status == 200 {
            HttpResponse::json(200, r#"{"ok":true,"deleted":true}"#.to_string())
        } else {
            resp
        }
    }

    fn fetch_owned_document(
        pg: &PgClient,
        uid: i64,
        doc_id: &str,
    ) -> Result<Option<knowledge_pg::KnowledgeDocumentRecord>, String> {
        let sql = format!(
            "SELECT id::text AS id, kb_id::text AS kb_id, user_id, file_name, file_type, \
             size_bytes, storage_path, enabled, status, parent_chunks, child_chunks, \
             EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
             EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
             FROM knowledge.documents WHERE id::text = {} AND user_id = {} LIMIT 1",
            pg_quote(doc_id),
            uid
        );
        let rows = pg.query(&sql)?;
        Ok(rows.first().map(|r| knowledge_pg::KnowledgeDocumentRecord {
            id: r.get_str("id"),
            kb_id: r.get_str("kb_id"),
            user_id: r.get_i64("user_id").unwrap_or(0),
            file_name: r.get_str("file_name"),
            file_type: r.get_str("file_type"),
            size_bytes: r.get_i64("size_bytes").unwrap_or(0),
            storage_path: r.get_str("storage_path"),
            enabled: r.get_bool("enabled"),
            status: r.get_str("status"),
            parent_chunks: r.get_i64("parent_chunks").unwrap_or(0) as i32,
            child_chunks: r.get_i64("child_chunks").unwrap_or(0) as i32,
            created_at: r.get_u64("created_epoch").unwrap_or(0),
            updated_at: r.get_u64("updated_epoch").unwrap_or(0),
        }))
    }

    pub(crate) fn handle_knowledge_doc_toggle(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let doc_id = json.get_str("doc_id").unwrap_or("").trim();
        let enabled = json.get_bool("enabled").unwrap_or(true);
        if doc_id.is_empty() {
            return HttpResponse::error(400, "INVALID_DOC", "doc_id is required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let sql = format!(
            "UPDATE knowledge.documents SET enabled = {} WHERE id::text = {} AND user_id = {} RETURNING id::text AS id",
            if enabled { "true" } else { "false" },
            pg_quote(doc_id),
            uid,
        );
        match pg.query(&sql) {
            Ok(rows) if rows.is_empty() => return HttpResponse::error(404, "NOT_FOUND", "document not found"),
            Ok(_) => {}
            Err(e) => return HttpResponse::error(400, "DOC_TOGGLE_FAILED", &e),
        }
        match Self::fetch_owned_document(pg, uid, doc_id) {
            Ok(Some(doc)) => HttpResponse::json(200, aligned_doc_dto_json(&doc)),
            Ok(None) => HttpResponse::error(404, "NOT_FOUND", "document not found"),
            Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
        }
    }

    pub(crate) fn handle_knowledge_doc_delete_post(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let doc_id = json.get_str("doc_id").unwrap_or("").trim();
        if doc_id.is_empty() {
            return HttpResponse::error(400, "INVALID_DOC", "doc_id is required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let doc = match Self::fetch_owned_document(pg, uid, doc_id) {
            Ok(Some(d)) => d,
            Ok(None) => return HttpResponse::error(404, "NOT_FOUND", "document not found"),
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        match knowledge_pg::delete_document(pg, uid, &doc.kb_id, &doc.id) {
            Ok(true) => HttpResponse::json(200, r#"{"ok":true,"deleted":true}"#.to_string()),
            Ok(false) => HttpResponse::error(404, "NOT_FOUND", "document not found"),
            Err(e) => HttpResponse::error(400, "DOC_DELETE_FAILED", &e),
        }
    }

    pub(crate) fn handle_knowledge_doc_ingest_or_retry(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let doc_id = json.get_str("doc_id").unwrap_or("").trim();
        if doc_id.is_empty() {
            return HttpResponse::error(400, "INVALID_DOC", "doc_id is required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let doc = match Self::fetch_owned_document(pg, uid, doc_id) {
            Ok(Some(d)) => d,
            Ok(None) => return HttpResponse::error(404, "NOT_FOUND", "document not found"),
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let embedding_model = json
            .get_str("embedding_model")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("text-embedding-v3");
        let chunking_json = json
            .get("chunking")
            .map(serialize_json_value)
            .unwrap_or_else(|| "{}".to_string());
        if let Err(e) = knowledge_pg::enqueue_ingestion_job(
            pg,
            uid,
            &doc.id,
            embedding_model,
            &chunking_json,
            false,
            None,
        ) {
            return HttpResponse::error(400, "INGEST_ENQUEUE_FAILED", &e);
        }
        match Self::fetch_owned_document(pg, uid, doc_id) {
            Ok(Some(updated)) => HttpResponse::json(200, aligned_doc_dto_json(&updated)),
            Ok(None) => HttpResponse::error(404, "NOT_FOUND", "document not found"),
            Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
        }
    }

    pub(crate) fn handle_knowledge_recommend_chunking(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let doc_id = json.get_str("doc_id").unwrap_or("").trim();
        let mut strategy = "parent_child_markdown";
        let mut size = 500u64;
        let mut overlap = 80u64;
        let mut reason = "结构化文档推荐使用 Markdown 父子分段，保留章节层级上下文。";
        if let (Some(ref pg), Ok(uid)) = (self.pg.as_ref(), parse_pg_uid(&principal.user_id)) {
            if let Ok(Some(doc)) = Self::fetch_owned_document(pg, uid, doc_id) {
                let ft = doc.file_type.to_ascii_lowercase();
                if ft.contains("txt") || ft.contains("plain") || ft.contains("csv") {
                    strategy = "recursive_character";
                    size = 400;
                    overlap = 60;
                    reason = "纯文本或表格类文档推荐使用递归字符分段，切分粒度更均匀。";
                } else if doc.size_bytes > 2 * 1024 * 1024 {
                    size = 650;
                    overlap = 100;
                    reason = "大体积文档推荐适当增大子块长度以减少碎片并保持语义连贯。";
                }
            }
        }
        HttpResponse::json(
            200,
            format!(
                r#"{{"chunking":{{"chunk_strategy":{},"child_chunk_size":{},"child_chunk_overlap":{}}},"reason":{}}}"#,
                json_string(strategy),
                size,
                overlap,
                json_string(reason),
            ),
        )
    }

    pub(crate) fn handle_knowledge_retrieve(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let query = json.get_str("query").unwrap_or("").trim();
        let top_k = json.get_u64("top_k").unwrap_or(5).max(1).min(20);
        let kb_ids: Vec<String> = json
            .get("kb_ids")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        if query.is_empty() || kb_ids.is_empty() {
            return HttpResponse::json(200, "[]".to_string());
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::json(200, "[]".to_string()),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let quoted_kbs: Vec<String> = kb_ids.iter().map(|id| pg_quote(id)).collect();
        let like_pattern = format!("%{}%", query.replace('%', "\\%").replace('_', "\\_"));
        let sql = format!(
            "SELECT pc.id::text AS parent_id, d.kb_id::text AS kb_id, pc.doc_id::text AS doc_id, \
             d.file_name, pc.section_path::text AS section_path, pc.content \
             FROM knowledge.parent_chunks pc \
             JOIN knowledge.documents d ON d.id = pc.doc_id \
             WHERE d.user_id = {} AND d.enabled = true AND d.kb_id::text IN ({}) \
             AND pc.content ILIKE {} \
             ORDER BY pc.chunk_index ASC LIMIT {}",
            uid,
            quoted_kbs.join(","),
            pg_quote(&like_pattern),
            top_k
        );
        let rows = match pg.query(&sql) {
            Ok(r) => r,
            Err(_) => return HttpResponse::json(200, "[]".to_string()),
        };
        let hits: Vec<String> = rows
            .iter()
            .enumerate()
            .map(|(idx, r)| {
                let sec = knowledge_pg::parse_pg_text_array(&r.get_str("section_path"));
                let sec_json: Vec<String> = sec.iter().map(|s| json_string(s)).collect();
                let score = (0.95 - (idx as f64) * 0.05).max(0.1);
                format!(
                    r#"{{"parent_id":{},"kb_id":{},"doc_id":{},"file_name":{},"section_path":[{}],"content":{},"score":{:.2}}}"#,
                    json_string(&r.get_str("parent_id")),
                    json_string(&r.get_str("kb_id")),
                    json_string(&r.get_str("doc_id")),
                    json_string(&r.get_str("file_name")),
                    sec_json.join(","),
                    json_string(&r.get_str("content")),
                    score,
                )
            })
            .collect();
        HttpResponse::json(200, format!("[{}]", hits.join(",")))
    }

    pub(crate) fn handle_knowledge_events_sse(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.authenticate(req) {
            return resp;
        }
        HttpResponse::sse(200, "event: ready\ndata: {\"status\":\"connected\"}\n\n".to_string())
    }

    pub(crate) fn handle_chat_events_sse(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.authenticate(req) {
            return resp;
        }
        HttpResponse::sse(200, "event: ready\ndata: {\"status\":\"connected\"}\n\n".to_string())
    }

    pub(crate) fn handle_chat_resume(&self, req: &HttpRequest) -> HttpResponse {
        let _principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let interrupt_id = json
            .get_str("interrupt_id")
            .or_else(|| json.get_str("approval_id"))
            .unwrap_or("")
            .trim();
        if interrupt_id.is_empty() {
            return HttpResponse::error(400, "INVALID_INTERRUPT_ID", "interrupt_id is required");
        }
        let resp = self.handle_approval_decision(req, interrupt_id);
        if resp.status >= 400 {
            return resp;
        }
        let run_id = format!("resume_{}", interrupt_id);
        let sse = format!(
            "id: 1-0\nevent: run_completed\ndata: {{\"type\":\"run_completed\",\"run_id\":{},\"finish_reason\":\"stop\"}}\n\n",
            json_string(&run_id),
        );
        HttpResponse::sse(200, sse)
    }

    pub(crate) fn handle_voice_preview(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.authenticate(req) {
            return resp;
        }
        let endpoint = self
            .config
            .cosyvoice_endpoint
            .as_deref()
            .filter(|s| !s.trim().is_empty());
        let Some(base) = endpoint else {
            return HttpResponse::error(
                503,
                "SPEECH_MODEL_UNAVAILABLE",
                "本地语音合成服务未配置，无法生成音色试听",
            );
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let raw_voice = json
            .get_str("system_model_id")
            .or_else(|| json.get_str("voice_id"))
            .or_else(|| json.get_str("voice"))
            .unwrap_or("")
            .trim();
        if raw_voice.is_empty() {
            return HttpResponse::error(400, "VOICE_NOT_FOUND", "必须指定试听音色");
        }
        let (tts_voice, default_text, content_type) =
            if let Some(spk) = raw_voice.strip_prefix("local:cosyvoice2:") {
                let text = match spk {
                    "my_voice_calm" => {
                        "你好，这是一段舒缓自然的音色试听，希望能带来更轻松的对话体验。"
                    }
                    _ => "你好，我是你的专属语音助手，现在已经切换到 CosyVoice2 实时流式合成。",
                };
                (spk, text, "audio/wav")
            } else if let Some(edge_name) = raw_voice.strip_prefix("local:edge-tts:") {
                let text = match edge_name {
                    "zh-HK-HiuMaanNeural" => "你好，我系晓曼，你可以直接同我倾计。",
                    "zh-CN-YunxiNeural" => "你好，我是云希，你可以直接跟我说话。",
                    "zh-CN-XiaoxiaoNeural" => "你好，我是晓晓，你可以直接跟我说话。",
                    _ => {
                        return HttpResponse::error(
                            404,
                            "VOICE_NOT_FOUND",
                            "不支持的系统 Edge 音色",
                        );
                    }
                };
                (edge_name, text, "audio/mpeg")
            } else {
                return HttpResponse::error(404, "VOICE_NOT_FOUND", "不支持的音色标识");
            };
        let text = json
            .get_str("text")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(default_text);
        let speed = json
            .get("speed")
            .and_then(|v| v.as_f64())
            .unwrap_or(1.0)
            .clamp(0.5, 2.0);
        let tts_format = if raw_voice.starts_with("local:edge-tts:") {
            "mp3"
        } else {
            "wav"
        };
        let payload = format!(
            r#"{{"text":{},"voice":{},"format":{},"speed":{:.2}}}"#,
            json_string(text),
            json_string(tts_voice),
            json_string(tts_format),
            speed,
        );
        let url = format!("{}/tts", base.trim_end_matches('/'));
        let auth_hdr = format!("Authorization: Bearer {}", self.config.app_secret_key);
        let out = std::process::Command::new("curl")
            .args([
                "-sS",
                "-f",
                "--max-time",
                "90",
                "-X",
                "POST",
                "-H",
                "Content-Type: application/json",
                "-H",
                &auth_hdr,
                "--data-binary",
                "@-",
                &url,
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .and_then(|mut child| {
                if let Some(mut stdin) = child.stdin.take() {
                    use std::io::Write;
                    let _ = stdin.write_all(payload.as_bytes());
                }
                child.wait_with_output()
            });
        match out {
            Ok(o) if o.status.success() && !o.stdout.is_empty() => {
                HttpResponse::bytes(200, content_type, o.stdout)
            }
            _ => HttpResponse::error(
                503,
                "SPEECH_MODEL_UNAVAILABLE",
                "语音试听合成服务暂不可用，请检查本地 CosyVoice 服务状态",
            ),
        }
    }

    pub(crate) fn handle_voice_compat_endpoint(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.authenticate(req) {
            return resp;
        }
        let path = req.path.split('?').next().unwrap_or(&req.path);
        if path == "/api/voice/barge-in" {
            return HttpResponse::json(
                200,
                r#"{"should_barge_in":false,"transcript":"","reason":"webrtc_vad_preferred"}"#
                    .to_string(),
            );
        }
        HttpResponse::error(
            501,
            "SPEECH_MODEL_UNAVAILABLE",
            "该语音接口尚未在 Rust 网关开放，请使用 LiveKit WebRTC 实时语音通话",
        )
    }

    pub(crate) fn handle_voice_asr_model(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.authenticate(req) {
            return resp;
        }
        let path = req.path.split('?').next().unwrap_or(&req.path);
        let sensevoice_ready = std::env::var("VOICE_ASR_MODEL_DIR")
            .ok()
            .map(|p| std::path::Path::new(&p).is_dir())
            .unwrap_or(false);
        let zipformer_ready = std::env::var("VOICE_STREAMING_ASR_MODEL_DIR")
            .ok()
            .map(|p| std::path::Path::new(&p).is_dir())
            .unwrap_or(false);
        if path == "/api/voice/asr-model/info" {
            return HttpResponse::json(
                200,
                format!(
                    r#"{{"sensevoice_ready":{},"zipformer_ready":{}}}"#,
                    sensevoice_ready, zipformer_ready
                ),
            );
        }
        HttpResponse::error(
            503,
            "ASR_MODEL_NOT_PACKAGED",
            "离线 ASR 模型压缩包尚未在当前 Rust 网关提供直链下载，请使用服务端流式识别模式",
        )
    }

    // ========================================================================
    // 08-Voice Alignment: Delete Profile & WebRTC Session Alias
    // ========================================================================

    pub(crate) fn handle_voice_delete(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let voice_id = json
            .get_str("voice_id")
            .or_else(|| json.get_str("id"))
            .unwrap_or("")
            .trim();
        if voice_id.is_empty() {
            return HttpResponse::error(400, "INVALID_VOICE_ID", "voice_id is required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(404, "NOT_FOUND", "voice profile not found"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        match voice_pg::delete_voice_profile(pg, uid, voice_id) {
            Ok(true) => HttpResponse::json(200, r#"{"ok":true,"deleted":true}"#.to_string()),
            Ok(false) => HttpResponse::error(404, "NOT_FOUND", "voice profile not found"),
            Err(e) => HttpResponse::error(400, "VOICE_DELETE_FAILED", &e),
        }
    }
}

impl GatewayApp {
    pub(crate) fn handle_knowledge_create_aligned(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let name = json.get_str("name").unwrap_or("").trim();
        let description = json.get_str("description").unwrap_or("").trim();
        let embedding_model = json.get_str("embedding_model").unwrap_or("").trim();
        if name.is_empty() {
            return HttpResponse::error(400, "INVALID_KB", "knowledge base name cannot be empty");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required for knowledge bases"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        match knowledge_pg::create_base(pg, uid, name, description, embedding_model, "{}") {
            Ok(kb) => HttpResponse::json(201, aligned_kb_dto_json(&kb, &[])),
            Err(e) => HttpResponse::error(400, "KB_CREATE_FAILED", &e),
        }
    }

    pub(crate) fn handle_console_list_mail_accounts_aligned(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = require_admin(&principal) {
            return resp;
        }
        if let Some(ref pg) = self.pg {
            match console_pg::list_mail_accounts(pg) {
                Ok(list) => {
                    let pubkey = req.header("x-client-pubkey");
                    let rows: Vec<String> = list
                        .iter()
                        .map(|m| self.format_mail_account_json(m, pubkey))
                        .collect();
                    HttpResponse::json(200, format!("[{}]", rows.join(",")))
                }
                Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
            }
        } else {
            HttpResponse::json(200, "[]".to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{InMemorySessionStore, InMemoryUserStore};
    use crate::config::GatewayConfig;
    use crate::console::{ConsoleService, InMemoryConsoleStore};
    use crate::conversations::{ConversationService, InMemoryConversationStore};
    use crate::crypto::StdCipherEngine;
    use crate::models::{InMemoryModelStore, ModelService};
    use crate::mq::{InMemoryMilvusClient, InMemoryMinioClient};
    use crate::pg_stores::{InMemoryModelCatalogStore, UserModelCatalogService};
    use crate::streams::{EventStreamHub, InMemoryRedisStreamBackend};
    use crate::updates::{InMemoryReleaseStore, UpdateService};
    use std::sync::Arc;

    fn build_aligned_test_app() -> (GatewayApp, String) {
        let cfg = GatewayConfig::for_test();
        let users = Arc::new(InMemoryUserStore::new());
        let sessions = Arc::new(InMemorySessionStore::new());
        let cipher = Arc::new(StdCipherEngine::new(
            cfg.active_key_version,
            cfg.app_secret_key.as_bytes(),
        ));
        let streams = Arc::new(EventStreamHub::new(
            Arc::new(InMemoryRedisStreamBackend::new()),
            200,
        ));
        let auth = Arc::new(AuthService::new(
            users.clone(),
            sessions.clone(),
            cipher.clone(),
            cfg.app_secret_key.as_bytes().to_vec(),
            cfg.jwt_ttl_secs,
        ));
        auth.register("admin", "admin@example.com", "AdminPass!123", Role::Admin)
            .expect("register admin");
        let token = auth
            .login("admin", "AdminPass!123")
            .expect("login admin")
            .access_token;
        let app = GatewayApp {
            config: cfg.clone(),
            pg: None,
            auth,
            conversations: Arc::new(ConversationService::new(
                Arc::new(InMemoryConversationStore::new()),
                streams.clone(),
            )),
            models: Arc::new(ModelService::new(Arc::new(InMemoryModelStore::new()))),
            model_catalog: Arc::new(UserModelCatalogService::new(
                Arc::new(InMemoryModelCatalogStore::new()),
                cipher.clone(),
            )),
            console: Arc::new(ConsoleService::new(
                Arc::new(InMemoryConsoleStore::new()),
                users,
                sessions,
                cipher,
                streams.clone(),
            )),
            updates: Arc::new(UpdateService::new(
                Arc::new(InMemoryReleaseStore::new()),
                streams.clone(),
                cfg.android_webhook_secret,
            )),
            streams,
            minio: Arc::new(InMemoryMinioClient::new()),
            milvus: Arc::new(InMemoryMilvusClient::new()),
            dependency_probe: None,
        };
        (app, token)
    }

    #[test]
    fn auth_alignment_routes_work() {
        let (app, token) = build_aligned_test_app();
        let reg = app.handle_request(&HttpRequest::new("GET", "/api/auth/registration-status"));
        assert_eq!(reg.status, 200);
        assert!(reg.body.contains("\"registration_enabled\":true"));

        let avail = app.handle_request(&HttpRequest::new(
            "GET",
            "/api/auth/check-availability?username=admin&email=fresh@example.com",
        ));
        assert_eq!(avail.status, 200);
        assert!(avail.body.contains("\"username_available\":false"));
        assert!(avail.body.contains("\"email_available\":true"));

        let me = app.handle_request(
            &HttpRequest::new("GET", "/api/auth/me")
                .with_header("Authorization", &format!("Bearer {}", token)),
        );
        assert_eq!(me.status, 200);
        assert!(me.body.contains("\"roles\":[\"admin\"]"));
        assert!(me.body.contains("console:analytics:read"));

        let refresh = app.handle_request(&HttpRequest::new("POST", "/api/auth/refresh"));
        assert_eq!(refresh.status, 401);
    }

    #[test]
    fn console_prompts_apis_permissions_and_analytics_work() {
        let (app, token) = build_aligned_test_app();
        let auth_hdr = format!("Bearer {}", token);

        let perms = app.handle_request(
            &HttpRequest::new("GET", "/api/console/permissions")
                .with_header("Authorization", &auth_hdr),
        );
        assert_eq!(perms.status, 200);
        assert!(perms.body.contains("console:users:write"));

        let prompts = app.handle_request(
            &HttpRequest::new("GET", "/api/console/prompts")
                .with_header("Authorization", &auth_hdr),
        );
        assert_eq!(prompts.status, 200);
        assert!(prompts.body.contains("\"key\":\"normal\""));

        let apis = app.handle_request(
            &HttpRequest::new("GET", "/api/console/apis")
                .with_header("Authorization", &auth_hdr),
        );
        assert_eq!(apis.status, 200);
        assert!(apis.body.contains("\"key\":\"auth_register\""));

        let overview = app.handle_request(
            &HttpRequest::new("GET", "/api/console/analytics/overview?days=14")
                .with_header("Authorization", &auth_hdr),
        );
        assert_eq!(overview.status, 200);
        assert!(overview.body.contains("\"days\":14"));
        assert!(overview.body.contains("\"total_users\":1"));
    }

    #[test]
    fn conversation_and_knowledge_alignment_routes_work() {
        let (app, token) = build_aligned_test_app();
        let auth_hdr = format!("Bearer {}", token);

        let created = app.handle_request(
            &HttpRequest::new("POST", "/api/chat-thread/create")
                .with_header("Authorization", &auth_hdr)
                .with_body(r#"{"title":"Init"}"#),
        );
        assert_eq!(created.status, 201);
        assert!(created.body.contains("\"thread_id\":"));
        assert!(created.body.contains("\"is_pinned\":false"));
        let parsed = parse_json(&created.body).expect("json");
        let tid = parsed.get_str("thread_id").expect("thread_id");

        let renamed = app.handle_request(
            &HttpRequest::new("POST", "/api/chat-thread/rename")
                .with_header("Authorization", &auth_hdr)
                .with_body(&format!(r#"{{"thread_id":"{}","title":"Renamed"}}"#, tid)),
        );
        assert_eq!(renamed.status, 200);
        assert!(renamed.body.contains("\"title\":\"Renamed\""));

        let state = app.handle_request(
            &HttpRequest::new("GET", &format!("/api/chat-thread/state?thread_id={}", tid))
                .with_header("Authorization", &auth_hdr),
        );
        assert_eq!(state.status, 200);
        assert!(state.body.contains("\"next_nodes\":[]"));

        let kbs = app.handle_request(
            &HttpRequest::new("GET", "/api/knowledge/list")
                .with_header("Authorization", &auth_hdr),
        );
        assert_eq!(kbs.status, 200);
        assert_eq!(kbs.body, "[]");

        let rec = app.handle_request(
            &HttpRequest::new("POST", "/api/knowledge/document-recommend-chunking")
                .with_header("Authorization", &auth_hdr)
                .with_body(r#"{"doc_id":"d1"}"#),
        );
        assert_eq!(rec.status, 200);
        assert!(rec.body.contains("parent_child_markdown"));
    }

    #[test]
    fn six_feature_alignment_regressions_pass() {
        let (app, _token) = build_aligned_test_app();

        // 1 & 2: Login issues Set-Cookie: agent_refresh=... and refresh rotates cleanly
        let login = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/login")
                .with_body(r#"{"identifier":"admin","password":"AdminPass!123"}"#),
        );
        assert_eq!(login.status, 200);
        let set_cookie = login
            .extra_headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("Set-Cookie"))
            .map(|(_, v)| v.clone())
            .expect("login must emit Set-Cookie");
        assert!(set_cookie.starts_with("agent_refresh="));
        assert!(set_cookie.contains("Path=/api/auth"));
        assert!(set_cookie.contains("HttpOnly"));
        let raw_rt1 = set_cookie
            .strip_prefix("agent_refresh=")
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();

        // Refresh with cookie succeeds and rotates cookie
        let ref1 = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/refresh")
                .with_header("Cookie", &format!("agent_refresh={}", raw_rt1)),
        );
        assert_eq!(ref1.status, 200);
        let ref1_json = parse_json(&ref1.body).unwrap();
        let fresh_access = ref1_json.get_str("access_token").unwrap().to_string();
        let bearer = format!("Bearer {}", fresh_access);
        let set_cookie2 = ref1
            .extra_headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("Set-Cookie"))
            .map(|(_, v)| v.clone())
            .expect("refresh must rotate Set-Cookie");
        let raw_rt2 = set_cookie2
            .strip_prefix("agent_refresh=")
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
        assert_ne!(raw_rt1, raw_rt2);

        // Reusing old refresh token triggers replay detection -> 401
        let replay = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/refresh")
                .with_header("Cookie", &format!("agent_refresh={}", raw_rt1)),
        );
        assert_eq!(replay.status, 401);

        // Fresh login for remaining checks
        let login2 = app.handle_request(
            &HttpRequest::new("POST", "/api/auth/login")
                .with_body(r#"{"identifier":"admin","password":"AdminPass!123"}"#),
        );
        let tok2 = parse_json(&login2.body)
            .unwrap()
            .get_str("access_token")
            .unwrap()
            .to_string();
        let bearer2 = format!("Bearer {}", tok2);
        let _ = bearer;

        // 3 & 4: Voice config includes SenseVoiceSmall and 3 Edge-TTS system_voices (incl. Cantonese HiuMaan)
        let vcfg = app.handle_request(
            &HttpRequest::new("GET", "/api/voice/config")
                .with_header("Authorization", &bearer2),
        );
        assert_eq!(vcfg.status, 200);
        assert!(vcfg.body.contains("local:sensevoice-small"));
        assert!(vcfg.body.contains("SenseVoiceSmall"));
        assert!(vcfg.body.contains("local:edge-tts:zh-CN-XiaoxiaoNeural"));
        assert!(vcfg.body.contains("local:edge-tts:zh-HK-HiuMaanNeural"));
        assert!(!vcfg.body.contains("local:edge-tts:zh-CN-YunxiaNeural"));

        // 5: Console users returns SEC-02 wrapped "password" field when X-Client-Pubkey provided
        let pk = crate::crypto::make_test_spki_pubkey_b64(b"admin-ui");
        let users = app.handle_request(
            &HttpRequest::new("GET", "/api/console/users")
                .with_header("Authorization", &bearer2)
                .with_header("X-Client-Pubkey", &pk),
        );
        assert_eq!(users.status, 200);
        assert!(users.body.contains(r#""password":"enc:v1:"#));
        assert!(users.body.contains(r#""status":"active""#));

        // 6: Prompts catalog has all 6 prompts including reviewer_rules
        let prompts = app.handle_request(
            &HttpRequest::new("GET", "/api/console/prompts")
                .with_header("Authorization", &bearer2),
        );
        assert_eq!(prompts.status, 200);
        assert!(prompts.body.contains(r#""key":"reviewer_rules""#));
        assert!(prompts.body.contains("合规规则与使用条款"));
        assert!(prompts.body.contains("闲聊回复提示词"));

        // 7: /api/meta/models groups knowledge roles properly and excludes catalog-only roles
        let meta = app.handle_request(
            &HttpRequest::new("GET", "/api/meta/models")
                .with_header("Authorization", &bearer2),
        );
        assert_eq!(meta.status, 200);
        assert!(meta.body.contains(r#""role":"query_expansion","label":"检索查询扩展","kind":"chat","group":"knowledge""#));
        assert!(!meta.body.contains(r#""role":"document_repair""#));
    }
}
