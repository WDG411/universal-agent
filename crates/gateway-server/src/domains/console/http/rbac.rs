//! Fine-grained RBAC permission lookup and enforcement backed by
//! `identity.user_roles` + `identity.role_permissions`.

use crate::auth::{AuthPrincipal, Role, UserRecord};
use crate::http::{format_unix_iso, json_user_id, GatewayApp, HttpResponse};
use crate::json::json_string;

use super::ALL_ADMIN_PERMISSIONS;

impl GatewayApp {
    /// Resolves a user's real role codes and granted permission codes from PostgreSQL.
    /// `admin` role always grants all `ALL_ADMIN_PERMISSIONS`.
    pub(crate) async fn load_user_roles_and_permissions(
        &self,
        user_id: &str,
        fallback_role: Role,
    ) -> (Vec<String>, Vec<String>) {
        if fallback_role == Role::Admin {
            let perms: Vec<String> = ALL_ADMIN_PERMISSIONS
                .iter()
                .map(|(code, _, _)| (*code).to_string())
                .collect();
            let mut roles = vec!["admin".to_string()];
            if let (Some(ref pg), Ok(uid)) = (self.pg.as_ref(), user_id.trim().parse::<i64>()) {
                if let Ok(rows) = pg
                    .query_params(
                        "SELECT role_code FROM identity.user_roles WHERE user_id = $1 ORDER BY role_code ASC",
                        &[&uid],
                    )
                    .await
                {
                    let db_roles: Vec<String> = rows
                        .iter()
                        .map(|r| r.get_str("role_code"))
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !db_roles.is_empty() {
                        roles = db_roles;
                    }
                }
            }
            return (roles, perms);
        }

        let (Some(ref pg), Ok(uid)) = (self.pg.as_ref(), user_id.trim().parse::<i64>()) else {
            return (vec!["user".to_string()], Vec::new());
        };
        let role_rows = pg
            .query_params(
                "SELECT role_code FROM identity.user_roles WHERE user_id = $1 ORDER BY role_code ASC",
                &[&uid],
            )
            .await
            .unwrap_or_default();
        let mut roles: Vec<String> = role_rows
            .iter()
            .map(|r| r.get_str("role_code"))
            .filter(|s| !s.is_empty())
            .collect();
        if roles.is_empty() {
            roles.push("user".to_string());
        }
        if roles.iter().any(|r| r == "admin") {
            let perms: Vec<String> = ALL_ADMIN_PERMISSIONS
                .iter()
                .map(|(code, _, _)| (*code).to_string())
                .collect();
            return (roles, perms);
        }
        let perm_rows = pg
            .query_params(
                "SELECT DISTINCT rp.permission_code \
                 FROM identity.user_roles ur \
                 JOIN identity.role_permissions rp ON rp.role_code = ur.role_code \
                 WHERE ur.user_id = $1 \
                 ORDER BY rp.permission_code ASC",
                &[&uid],
            )
            .await
            .unwrap_or_default();
        let perms: Vec<String> = perm_rows
            .iter()
            .map(|r| r.get_str("permission_code"))
            .filter(|s| !s.is_empty())
            .collect();
        (roles, perms)
    }

    /// Formats a user DTO JSON with real DB-backed `roles` and `permissions`.
    pub(crate) async fn user_dto_json_with_rbac(&self, u: &UserRecord) -> String {
        let (roles, perms) = self.load_user_roles_and_permissions(&u.id, u.role).await;
        let primary_role = if u.role == Role::Admin || roles.iter().any(|r| r == "admin") {
            "admin"
        } else {
            roles
                .first()
                .map(String::as_str)
                .filter(|s| *s != "user")
                .unwrap_or("member")
        };
        let roles_json: Vec<String> = roles.iter().map(|r| json_string(r)).collect();
        let perms_json: Vec<String> = perms.iter().map(|p| json_string(p)).collect();
        format!(
            r#"{{"id":{},"username":{},"display_name":{},"email":{},"role":{},"roles":[{}],"permissions":[{}],"is_active":{},"created_at":{}}}"#,
            json_user_id(&u.id),
            json_string(&u.username),
            json_string(&u.username),
            json_string(&u.email),
            json_string(primary_role),
            roles_json.join(","),
            perms_json.join(","),
            u.is_active,
            json_string(&format_unix_iso(u.created_at)),
        )
    }

    /// Checks fine-grained RBAC permission for a console endpoint.
    /// Super-admins (`Role::Admin`) always pass; custom roles pass when any of their assigned
    /// `identity.role_permissions` grants `permission_code`.
    pub(crate) async fn require_permission(
        &self,
        principal: &AuthPrincipal,
        permission_code: &str,
    ) -> Result<(), HttpResponse> {
        if principal.role == Role::Admin {
            return Ok(());
        }
        if let (Some(ref pg), Ok(uid)) = (self.pg.as_ref(), principal.user_id.trim().parse::<i64>())
        {
            let allowed = pg
                .query_params(
                    "SELECT 1 FROM identity.user_roles ur \
                     LEFT JOIN identity.role_permissions rp ON rp.role_code = ur.role_code \
                     WHERE ur.user_id = $1 AND (ur.role_code = 'admin' OR rp.permission_code = $2) \
                     LIMIT 1",
                    &[&uid, &permission_code],
                )
                .await
                .map(|rows| !rows.is_empty())
                .unwrap_or(false);
            if allowed {
                return Ok(());
            }
        }
        Err(HttpResponse::error(
            403,
            "FORBIDDEN",
            &format!("permission required: {permission_code}"),
        ))
    }
}
