use std::collections::BTreeMap;

use crate::auth::Role;
use crate::console::ConsoleError;
use crate::crypto::{parse_client_pubkey_header, wrap_optional_secret};
use crate::http::{format_unix_iso, json_user_id, GatewayApp, HttpRequest, HttpResponse};
use crate::http_aligned::parse_pg_uid;
use crate::json::{json_opt_string, json_string, parse_json};
use crate::modules::{
    auth_pg::PgRefreshSessionStore,
    console_pg::{self, AdminUserMutationAction},
};
use crate::pg::PgClient;

impl GatewayApp {
    pub(crate) async fn handle_admin_list_users(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "console:users:read").await {
            return resp;
        }
        let pubkey_hdr = req.header("x-client-pubkey");
        let mut active_sessions_map: BTreeMap<String, i64> = BTreeMap::new();
        let mut roles_by_uid: BTreeMap<String, Vec<String>> = BTreeMap::new();
        if let Some(ref pg) = self.pg {
            if let Ok(srows) = pg
                .query_params(
                    "SELECT user_id::text AS uid, COUNT(*) AS cnt FROM identity.sessions \
                     WHERE revoked_at IS NULL AND expires_at > NOW() GROUP BY user_id",
                    &[],
                )
                .await
            {
                for sr in &srows {
                    active_sessions_map.insert(sr.get_str("uid"), sr.get_i64("cnt").unwrap_or(0));
                }
            }
            if let Ok(rrows) = pg
                .query_params(
                    "SELECT user_id::text AS uid, role_code FROM identity.user_roles ORDER BY role_code ASC",
                    &[],
                )
                .await
            {
                for rr in &rrows {
                    let rc = rr.get_str("role_code");
                    if !rc.is_empty() {
                        roles_by_uid.entry(rr.get_str("uid")).or_default().push(rc);
                    }
                }
            }
        }
        let authorized_principal = crate::auth::AuthPrincipal {
            user_id: principal.user_id.clone(),
            session_id: principal.session_id.clone(),
            role: Role::Admin,
        };
        match self.console.admin_list_users(&authorized_principal, pubkey_hdr).await {
            Ok(users) => {
                let rows: Vec<String> = users
                    .iter()
                    .map(|u| {
                        let mut roles = roles_by_uid.get(&u.id).cloned().unwrap_or_default();
                        if roles.is_empty() {
                            roles.push(match u.role {
                                Role::Admin => "admin".to_string(),
                                Role::User => "user".to_string(),
                            });
                        }
                        let primary_role = if roles.iter().any(|r| r == "admin") {
                            "admin"
                        } else {
                            roles[0].as_str()
                        };
                        let roles_json: Vec<String> = roles.iter().map(|r| json_string(r)).collect();
                        let status_str = if u.is_active { "active" } else { "disabled" };
                        let active_sess = active_sessions_map.get(&u.id).copied().unwrap_or(0);
                        format!(
                            r#"{{"id":{},"username":{},"display_name":{},"email":{},"status":{},"is_active":{},"role":{},"roles":[{}],"password_key_version":{},"password":{},"password_encrypted":{},"active_sessions":{},"created_at":{},"last_login_at":null}}"#,
                            json_user_id(&u.id),
                            json_string(&u.username),
                            json_string(&u.username),
                            json_string(&u.email),
                            json_string(status_str),
                            u.is_active,
                            json_string(primary_role),
                            roles_json.join(","),
                            json_string(&format!("v{}", u.password_key_version)),
                            json_opt_string(u.password_encrypted.as_deref()),
                            json_opt_string(u.password_encrypted.as_deref()),
                            active_sess,
                            json_string(&format_unix_iso(u.created_at)),
                        )
                    })
                    .collect();
                HttpResponse::json(200, format!("[{}]", rows.join(",")))
            }
            Err(ConsoleError::Forbidden) => {
                HttpResponse::error(403, "FORBIDDEN", "admin role required")
            }
            Err(ConsoleError::InvalidClientPubkey(m)) => {
                HttpResponse::error(400, "INVALID_CLIENT_PUBKEY", &m)
            }
            Err(e) => HttpResponse::error(500, "ADMIN_ERROR", &e.to_string()),
        }
    }
    // ========================================================================
    // 03-Console Users Alignment (with Anti-Self-Lockout Guard)
    // ========================================================================

    async fn fetch_console_user_json(
        &self,
        pg: &PgClient,
        target_uid: i64,
        pubkey_hdr: Option<&str>,
    ) -> Result<String, String> {
        let pubkey_opt = parse_client_pubkey_header(pubkey_hdr).map_err(|e| e.to_string())?;
        let rows = pg.query_params(
            "SELECT u.id, u.username, u.email, u.status, u.password_hash, \
             EXTRACT(EPOCH FROM u.created_at)::bigint AS created_epoch, \
             (SELECT COUNT(*) FROM identity.sessions s WHERE s.user_id = u.id AND s.revoked_at IS NULL AND s.expires_at > NOW()) AS active_sessions \
             FROM identity.users u WHERE u.id = $1 LIMIT 1",
            &[&target_uid],
        ).await?;
        let row = rows
            .first()
            .ok_or_else(|| format!("user {} not found", target_uid))?;
        let role_rows = pg.query_params(
            "SELECT role_code FROM identity.user_roles WHERE user_id = $1 ORDER BY role_code ASC",
            &[&target_uid],
        ).await?;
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

    async fn count_active_admins(pg: &PgClient) -> (i64, Vec<i64>) {
        let rows = pg
            .query_params(
                "SELECT u.id FROM identity.users u \
                 JOIN identity.user_roles ur ON ur.user_id = u.id \
                 WHERE ur.role_code = 'admin' AND u.status = 'active'",
                &[],
            )
            .await
            .unwrap_or_default();
        let ids: Vec<i64> = rows.iter().filter_map(|r| r.get_i64("id")).collect();
        (ids.len() as i64, ids)
    }

    pub(crate) async fn handle_console_user_update(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "console:users:write").await {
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
        let (active_admin_count, admin_ids) = Self::count_active_admins(pg).await;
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

        let mut conn = match pg.acquire().await {
            Ok(c) => c,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let tx = match conn.begin().await {
            Ok(t) => t,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let update_res = if let Some(pwd) = raw_password {
            if pwd.len() < 6 {
                return HttpResponse::error(400, "WEAK_PASSWORD", "密码长度不能少于 6 位");
            }
            let ver = self.auth.cipher().active_key_version();
            let enc = match self.auth.cipher().encrypt_reversible(ver, pwd.as_bytes()) {
                Ok(c) => c,
                Err(e) => return HttpResponse::error(500, "CRYPTO_ERROR", &e.to_string()),
            };
            let ver_str = format!("v{}", ver);
            tx.query_params(
                "UPDATE identity.users \
                 SET username = $1, email = $2, status = $3, password_hash = $4, password_key_version = $5 \
                 WHERE id = $6 RETURNING id",
                &[&username, &email, &status, &enc, &ver_str, &target_uid],
            ).await
        } else {
            tx.query_params(
                "UPDATE identity.users SET username = $1, email = $2, status = $3 WHERE id = $4 RETURNING id",
                &[&username, &email, &status, &target_uid],
            ).await
        };
        match update_res {
            Ok(rows) if rows.is_empty() => {
                return HttpResponse::error(404, "USER_NOT_FOUND", "user not found");
            }
            Ok(_) => {}
            Err(e) => return HttpResponse::error(400, "USER_UPDATE_FAILED", &e),
        }

        if let Err(e) = tx.execute_params(
            "DELETE FROM identity.user_roles WHERE user_id = $1",
            &[&target_uid],
        ).await {
            return HttpResponse::error(400, "ROLE_ASSIGN_FAILED", &e);
        }
        if let Err(e) = tx.execute_params(
            "INSERT INTO identity.user_roles (user_id, role_code) VALUES ($1, $2) ON CONFLICT DO NOTHING",
            &[&target_uid, &role_code],
        ).await {
            return HttpResponse::error(400, "ROLE_ASSIGN_FAILED", &e);
        }
        if let Err(e) = tx.commit().await {
            return HttpResponse::error(500, "DB_ERROR", &e);
        }
        let role_demoted = target_is_admin && role_code != "admin";
        if status == "disabled" || raw_password.is_some() || role_demoted {
            let target_uid_str = target_uid.to_string();
            let store = PgRefreshSessionStore::new(pg.clone());
            let _ = store.revoke_all_user_sessions(&target_uid_str).await;
            self.auth.revoke_all_user_sessions(&target_uid_str).await;
        }
        match self.fetch_console_user_json(pg, target_uid, req.header("x-client-pubkey")).await {
            Ok(body) => HttpResponse::json(200, body),
            Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
        }
    }

    pub(crate) async fn handle_console_user_set_status(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "console:users:write").await {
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
        let (active_admin_count, admin_ids) = Self::count_active_admins(pg).await;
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
        match pg.query_params(
            "UPDATE identity.users SET status = $1 WHERE id = $2 RETURNING id",
            &[&status, &target_uid],
        ).await {
            Ok(rows) if rows.is_empty() => {
                return HttpResponse::error(404, "USER_NOT_FOUND", "user not found");
            }
            Ok(_) => {}
            Err(e) => return HttpResponse::error(400, "STATUS_UPDATE_FAILED", &e),
        }
        if status == "disabled" {
            let target_uid_str = target_uid.to_string();
            let store = PgRefreshSessionStore::new(pg.clone());
            let _ = store.revoke_all_user_sessions(&target_uid_str).await;
            self.auth.revoke_all_user_sessions(&target_uid_str).await;
        }
        match self.fetch_console_user_json(pg, target_uid, req.header("x-client-pubkey")).await {
            Ok(body) => HttpResponse::json(200, body),
            Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
        }
    }

    pub(crate) async fn handle_console_user_revoke_sessions(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "console:users:write").await {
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
            if let Ok(n) = store.revoke_all_user_sessions(&target_uid).await {
                revoked += n;
            }
        }
        revoked += self.auth.revoke_all_user_sessions(&target_uid).await;
        HttpResponse::json(200, format!(r#"{{"ok":true,"revoked_sessions":{}}}"#, revoked))
    }

    pub(crate) async fn handle_console_user_delete(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "console:users:write").await {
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
        let (active_admin_count, admin_ids) = Self::count_active_admins(pg).await;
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
        let mut conn = match pg.acquire().await {
            Ok(c) => c,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let tx = match conn.begin().await {
            Ok(t) => t,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        match tx.query_params(
            "DELETE FROM identity.users WHERE id = $1 RETURNING id",
            &[&target_uid],
        ).await {
            Ok(rows) if rows.is_empty() => {
                return HttpResponse::error(404, "USER_NOT_FOUND", "user not found");
            }
            Ok(_) => {}
            Err(e) => return HttpResponse::error(400, "USER_DELETE_FAILED", &e),
        }
        if let Err(e) = tx.execute_params(
            "DELETE FROM identity.user_roles WHERE user_id = $1",
            &[&target_uid],
        ).await {
            return HttpResponse::error(500, "USER_DELETE_FAILED", &e);
        }
        if let Err(e) = tx.execute_params(
            "DELETE FROM identity.refresh_tokens \
             WHERE session_id IN (SELECT id FROM identity.sessions WHERE user_id = $1)",
            &[&target_uid],
        ).await {
            return HttpResponse::error(500, "USER_DELETE_FAILED", &e);
        }
        if let Err(e) = tx.execute_params(
            "DELETE FROM identity.sessions WHERE user_id = $1",
            &[&target_uid],
        ).await {
            return HttpResponse::error(500, "USER_DELETE_FAILED", &e);
        }
        if let Err(e) = tx.commit().await {
            return HttpResponse::error(500, "USER_DELETE_FAILED", &e);
        }
        let target_uid_str = target_uid.to_string();
        self.auth.revoke_all_user_sessions(&target_uid_str).await;
        HttpResponse::json(200, r#"{"ok":true}"#.to_string())
    }

}
