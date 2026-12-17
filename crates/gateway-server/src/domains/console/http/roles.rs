//! Console RBAC roles & permissions CRUD HTTP handlers.

use std::collections::BTreeMap;

use super::{pg_count_params, ALL_ADMIN_PERMISSIONS};
use crate::crypto::unix_now_secs;
use crate::http::{format_unix_iso, GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_string, parse_json};
use crate::modules::console_pg;

impl GatewayApp {
    pub(crate) async fn handle_console_list_roles_pg(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "console:roles:read").await {
            return resp;
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return self.handle_list_roles(req).await,
        };
        let roles = match console_pg::list_roles_with_permissions(pg).await {
            Ok(r) => r,
            Err(_) => return self.handle_list_roles(req).await,
        };
        let count_rows = pg
            .query_params(
                "SELECT role_code, COUNT(*) AS cnt FROM identity.user_roles GROUP BY role_code",
                &[],
            )
            .await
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

    pub(crate) async fn handle_console_list_permissions(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "console:roles:read").await {
            return resp;
        }
        if let Some(ref pg) = self.pg {
            if let Ok(perms) = console_pg::list_permissions(pg).await {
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

    pub(crate) async fn handle_console_create_role(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "console:roles:write").await {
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
        let mut conn = match pg.acquire().await {
            Ok(c) => c,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let tx = match conn.begin().await {
            Ok(t) => t,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        if let Err(e) = tx
            .query_params(
                "INSERT INTO identity.roles (code, name, description, is_system) VALUES ($1, $2, $3, false) RETURNING code",
                &[&code, &name, &description],
            )
            .await
        {
            return HttpResponse::error(400, "ROLE_CREATE_FAILED", &e);
        }
        for p in &perms {
            if let Err(e) = tx
                .execute_params(
                    "INSERT INTO identity.role_permissions (role_code, permission_code) VALUES ($1, $2) ON CONFLICT DO NOTHING",
                    &[&code, &p],
                )
                .await
            {
                return HttpResponse::error(400, "ROLE_CREATE_FAILED", &e);
            }
        }
        if let Err(e) = tx.commit().await {
            return HttpResponse::error(500, "ROLE_CREATE_FAILED", &e);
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

    pub(crate) async fn handle_console_update_role(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "console:roles:write").await {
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
        let mut conn = match pg.acquire().await {
            Ok(c) => c,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let tx = match conn.begin().await {
            Ok(t) => t,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let rows = match tx
            .query_params(
                "UPDATE identity.roles SET name = $1, description = $2 WHERE code = $3 \
                 RETURNING is_system, EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch",
                &[&name, &description, &code],
            )
            .await
        {
            Ok(r) if r.is_empty() => return HttpResponse::error(404, "ROLE_NOT_FOUND", "role not found"),
            Ok(r) => r,
            Err(e) => return HttpResponse::error(400, "ROLE_UPDATE_FAILED", &e),
        };
        let is_system = rows[0].get_bool("is_system");
        let created_at = rows[0].get_u64("created_epoch").unwrap_or(0);
        if let Err(e) = tx
            .execute_params(
                "DELETE FROM identity.role_permissions WHERE role_code = $1",
                &[&code],
            )
            .await
        {
            return HttpResponse::error(500, "ROLE_UPDATE_FAILED", &e);
        }
        for p in &perms {
            if let Err(e) = tx
                .execute_params(
                    "INSERT INTO identity.role_permissions (role_code, permission_code) VALUES ($1, $2) ON CONFLICT DO NOTHING",
                    &[&code, &p],
                )
                .await
            {
                return HttpResponse::error(400, "ROLE_UPDATE_FAILED", &e);
            }
        }
        if let Err(e) = tx.commit().await {
            return HttpResponse::error(500, "ROLE_UPDATE_FAILED", &e);
        }
        let uc = pg_count_params(
            pg,
            "SELECT COUNT(*) AS cnt FROM identity.user_roles WHERE role_code = $1",
            &[&code],
        )
        .await;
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

    pub(crate) async fn handle_console_delete_role(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Err(resp) = self.require_permission(&principal, "console:roles:write").await {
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
        let check = match pg
            .query_params(
                "SELECT is_system FROM identity.roles WHERE code = $1 LIMIT 1",
                &[&code],
            )
            .await
        {
            Ok(rows) => rows,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        if check.is_empty() {
            return HttpResponse::error(404, "ROLE_NOT_FOUND", "role not found");
        }
        if check[0].get_bool("is_system") {
            return HttpResponse::error(400, "SYSTEM_ROLE_LOCKED", "cannot delete system role");
        }
        let mut conn = match pg.acquire().await {
            Ok(c) => c,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let tx = match conn.begin().await {
            Ok(t) => t,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        match tx
            .query_params(
                "DELETE FROM identity.roles WHERE code = $1 RETURNING code",
                &[&code],
            )
            .await
        {
            Ok(rows) if rows.is_empty() => {
                return HttpResponse::error(404, "ROLE_NOT_FOUND", "role not found");
            }
            Ok(_) => {}
            Err(e) => return HttpResponse::error(400, "ROLE_DELETE_FAILED", &e),
        }
        if let Err(e) = tx
            .execute_params(
                "DELETE FROM identity.role_permissions WHERE role_code = $1",
                &[&code],
            )
            .await
        {
            return HttpResponse::error(500, "ROLE_DELETE_FAILED", &e);
        }
        if let Err(e) = tx
            .execute_params(
                "DELETE FROM identity.user_roles WHERE role_code = $1",
                &[&code],
            )
            .await
        {
            return HttpResponse::error(500, "ROLE_DELETE_FAILED", &e);
        }
        match tx.commit().await {
            Ok(()) => HttpResponse::json(200, r#"{"ok":true}"#.to_string()),
            Err(e) => HttpResponse::error(500, "ROLE_DELETE_FAILED", &e),
        }
    }
}
