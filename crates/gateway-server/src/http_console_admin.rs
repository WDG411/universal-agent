//! Console admin HTTP handlers (users, roles/permissions, announcements, mail, prompts, APIs, analytics).
//!
//! Pure standard library (zero external crates, rustc 1.63.0 compatible).

use std::collections::BTreeMap;

use crate::crypto::{parse_client_pubkey_header, unix_now_secs, wrap_optional_secret};
use crate::http::{format_unix_iso, GatewayApp, HttpRequest, HttpResponse};
use crate::http_aligned::{extract_query_param, parse_pg_uid, require_admin};
use crate::json::{json_opt_string, json_string, parse_json, JsonValue};
use crate::modules::{
    auth_pg::PgRefreshSessionStore,
    console_pg::{self, AdminUserMutationAction},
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

pub(crate) fn pg_count(pg: &PgClient, sql: &str) -> i64 {
    pg.query(sql)
        .ok()
        .and_then(|rows| rows.first().and_then(|r| r.get_i64("cnt")))
        .unwrap_or(0)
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
    let port_u16 = u16::try_from(port).map_err(|_| format!("invalid SMTP port: {}", port))?;
    crate::infra::smtp::send_email(
        &crate::infra::smtp::SmtpConfig {
            host,
            port: port_u16,
            use_tls,
            username,
            password,
        },
        &crate::infra::smtp::SmtpMessage {
            from_name,
            from_email,
            to_email,
            subject: "Universal Agent SMTP Test",
            body: "This is a connectivity test email from Universal Agent console.",
        },
    )
}

impl GatewayApp {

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
        let role_demoted = target_is_admin && role_code != "admin";
        if status == "disabled" || raw_password.is_some() || role_demoted {
            let target_uid_str = target_uid.to_string();
            let store = PgRefreshSessionStore::new(pg.clone());
            let _ = store.revoke_all_user_sessions(&target_uid_str);
            self.auth.revoke_all_user_sessions(&target_uid_str);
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
            let target_uid_str = target_uid.to_string();
            let store = PgRefreshSessionStore::new(pg.clone());
            let _ = store.revoke_all_user_sessions(&target_uid_str);
            self.auth.revoke_all_user_sessions(&target_uid_str);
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
        revoked += self.auth.revoke_all_user_sessions(&target_uid);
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
        let target_uid_str = target_uid.to_string();
        let store = PgRefreshSessionStore::new(pg.clone());
        let _ = store.revoke_all_user_sessions(&target_uid_str);
        self.auth.revoke_all_user_sessions(&target_uid_str);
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
