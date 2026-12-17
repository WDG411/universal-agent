//! Console admin HTTP handlers (users, roles/permissions, announcements, mail, prompts, APIs, analytics).
//!
//! Pure standard library (zero external crates, rustc 1.63.0 compatible).

mod apis_analytics;
mod mail;
pub(crate) mod metrics;
mod milvus_control;
mod prompts;
mod rbac;
mod roles;
mod tts_engines;
mod users_roles;

pub(crate) use metrics::{
    flush_pending_api_requests, has_active_smtp_sender, inc_daily_metric, record_api_request,
    send_verification_email_via_pool,
};
pub(crate) use prompts::resolve_system_prompt_value;
pub(crate) use tts_engines::is_tts_transition_active;

use crate::pg::PgClient;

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

pub(crate) async fn pg_count(pg: &PgClient, sql: &str) -> i64 {
    pg_count_params(pg, sql, &[]).await
}

pub(crate) async fn pg_count_params(
    pg: &PgClient,
    sql: &str,
    params: &[&(dyn tokio_postgres::types::ToSql + Sync)],
) -> i64 {
    pg.query_params(sql, params)
        .await
        .ok()
        .and_then(|rows| rows.first().and_then(|r| r.get_i64("cnt")))
        .unwrap_or(0)
}
