//! Model mutation (create/update/delete/set-role) and console credential handlers.

//! Model catalog, platform provider, and encrypted credential handlers for [`GatewayApp`].

use crate::console::ConsoleError;
use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_opt_string, json_string, parse_json};
use crate::modules::models_ext::{self, ModelPatch, ModelReferenceGuard};

impl GatewayApp {
    pub(crate) async fn handle_model_create(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let display_name = json.get_str("display_name").unwrap_or("");
        let upstream_name = json.get_str("upstream_name").unwrap_or("");
        let platform_id = json.get_str("platform_id").unwrap_or("");
        let kind = json.get_str("kind").unwrap_or("chat");
        let enabled = json.get_bool("enabled").unwrap_or(true);
        let temperature = json.get("temperature").and_then(|v| v.as_f64());
        let max_tokens = json.get_u64("max_tokens").map(|v| v as u32);
        let disable_thinking = json.get_bool("disable_thinking").unwrap_or(false);
        let dimensions = json.get_u64("dimensions").map(|v| v as u32);
        match self
            .model_catalog
            .create_model(
                &principal.user_id,
                display_name,
                upstream_name,
                platform_id,
                kind,
                enabled,
                temperature,
                max_tokens,
                disable_thinking,
                dimensions,
            )
            .await
        {
            Ok(m) => HttpResponse::json(
                201,
                format!(
                    r#"{{"ok":true,"id":{},"display_name":{},"upstream_name":{},"platform_id":{},"kind":{},"enabled":{}}}"#,
                    json_string(&m.id),
                    json_string(&m.display_name),
                    json_string(&m.upstream_name),
                    json_string(&m.platform_id),
                    json_string(&m.kind),
                    m.enabled,
                ),
            ),
            Err(e) => HttpResponse::error(400, "INVALID_MODEL", &e),
        }
    }

    pub(crate) async fn handle_model_update(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let id = json.get_str("id").unwrap_or("").trim();
        if id.is_empty() {
            return HttpResponse::error(400, "INVALID_MODEL", "model id is required");
        }
        let patch = ModelPatch {
            id: Some(id.to_string()),
            display_name: json.get_str("display_name").map(|s| s.to_string()),
            upstream_name: json.get_str("upstream_name").map(|s| s.to_string()),
            platform_id: json.get_str("platform_id").map(|s| s.to_string()),
            kind: json.get_str("kind").map(|s| s.to_string()),
            enabled: json.get_bool("enabled"),
            temperature: json.get("temperature").and_then(|v| v.as_f64()),
            max_tokens: json.get_u64("max_tokens").map(|v| v as u32),
            disable_thinking: json.get_bool("disable_thinking"),
            dimensions: json.get_u64("dimensions").map(|v| v as u32),
        };
        if let Some(ref pg) = self.pg {
            if patch.enabled == Some(false) {
                if let Err(err) =
                    ModelReferenceGuard::check_can_delete_or_disable(pg, &principal.user_id, id).await
                {
                    if err.starts_with("MODEL_IN_USE") {
                        return HttpResponse::error(409, "MODEL_IN_USE", &err);
                    }
                    return HttpResponse::error(500, "DB_ERROR", &err);
                }
            }
            return match models_ext::patch_user_model(pg, &principal.user_id, &patch).await {
                Ok(res) => HttpResponse::json(
                    200,
                    format!(
                        r#"{{"ok":true,"reindex_documents":0,"revision":{},"id":{},"display_name":{},"enabled":{}}}"#,
                        res.revision,
                        json_string(&res.model.id),
                        json_string(&res.model.display_name),
                        res.model.enabled,
                    ),
                ),
                Err(e) if e.contains("MODEL_NOT_FOUND") => {
                    HttpResponse::error(404, "MODEL_NOT_FOUND", &e)
                }
                Err(e) => HttpResponse::error(400, "INVALID_MODEL", &e),
            };
        }

        // In-memory partial toggle support when display_name/upstream_name/platform_id are omitted
        if patch.display_name.is_none()
            && patch.upstream_name.is_none()
            && patch.platform_id.is_none()
        {
            if let Some(en) = patch.enabled {
                return match self
                    .model_catalog
                    .set_model_enabled(&principal.user_id, id, en)
                    .await
                {
                    Ok(m) => HttpResponse::json(
                        200,
                        format!(
                            r#"{{"ok":true,"reindex_documents":0,"id":{},"display_name":{},"enabled":{}}}"#,
                            json_string(&m.id),
                            json_string(&m.display_name),
                            m.enabled,
                        ),
                    ),
                    Err(e) => HttpResponse::error(404, "MODEL_NOT_FOUND", &e),
                };
            }
        }
        match self
            .model_catalog
            .update_model(
                &principal.user_id,
                id,
                patch.display_name.as_deref().unwrap_or(""),
                patch.upstream_name.as_deref().unwrap_or(""),
                patch.platform_id.as_deref().unwrap_or(""),
                patch.kind.as_deref().unwrap_or("chat"),
                patch.enabled.unwrap_or(true),
                patch.temperature,
                patch.max_tokens,
                patch.disable_thinking.unwrap_or(false),
                patch.dimensions,
            )
            .await
        {
            Ok(m) => HttpResponse::json(
                200,
                format!(
                    r#"{{"ok":true,"reindex_documents":0,"id":{},"display_name":{},"enabled":{}}}"#,
                    json_string(&m.id),
                    json_string(&m.display_name),
                    m.enabled,
                ),
            ),
            Err(e) => HttpResponse::error(400, "INVALID_MODEL", &e),
        }
    }

    pub(crate) async fn handle_model_delete(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let id = json.get_str("id").unwrap_or("");
        if let Some(ref pg) = self.pg {
            if let Err(err) =
                ModelReferenceGuard::check_can_delete_or_disable(pg, &principal.user_id, id).await
            {
                if err.starts_with("MODEL_IN_USE") {
                    return HttpResponse::error(409, "MODEL_IN_USE", &err);
                }
                return HttpResponse::error(500, "DB_ERROR", &err);
            }
        }
        match self.model_catalog.delete_model(&principal.user_id, id).await {
            Ok(()) => HttpResponse::json(200, r#"{"ok":true}"#.to_string()),
            Err(e) => HttpResponse::error(404, "MODEL_NOT_FOUND", &e),
        }
    }

    pub(crate) async fn handle_model_set_role(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let role = json.get_str("role").unwrap_or("");
        let model_id = json.get_str("model_id").unwrap_or("");
        match self
            .model_catalog
            .set_role_binding(&principal.user_id, role, model_id)
            .await
        {
            Ok(()) => HttpResponse::json(200, r#"{"ok":true}"#.to_string()),
            Err(e) => HttpResponse::error(400, "INVALID_ROLE", &e),
        }
    }

    pub(crate) async fn handle_save_credential(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let provider = json.get_str("provider").unwrap_or("");
        let label = json.get_str("label").unwrap_or("");
        let secret = json.get_str("secret").unwrap_or("");
        match self
            .console
            .save_personal_credential(&principal, provider, label, secret)
            .await
        {
            Ok(c) => HttpResponse::json(
                201,
                format!(
                    r#"{{"id":{},"provider":{},"label":{},"updated_at":{}}}"#,
                    json_string(&c.id),
                    json_string(&c.provider),
                    json_string(&c.label),
                    c.updated_at
                ),
            ),
            Err(e) => HttpResponse::error(400, "INVALID_CREDENTIAL", &e.to_string()),
        }
    }

    pub(crate) async fn handle_get_credentials(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let pubkey_hdr = req.header("x-client-pubkey");
        match self
            .console
            .get_personal_credentials(&principal, pubkey_hdr)
            .await
        {
            Ok(creds) => {
                let rows: Vec<String> = creds
                    .iter()
                    .map(|c| {
                        format!(
                            r#"{{"id":{},"provider":{},"label":{},"secret_encrypted":{},"updated_at":{}}}"#,
                            json_string(&c.id),
                            json_string(&c.provider),
                            json_string(&c.label),
                            json_opt_string(c.secret_encrypted.as_deref()),
                            c.updated_at
                        )
                    })
                    .collect();
                HttpResponse::json(200, format!(r#"{{"credentials":[{}]}}"#, rows.join(",")))
            }
            Err(ConsoleError::InvalidClientPubkey(m)) => {
                HttpResponse::error(400, "INVALID_CLIENT_PUBKEY", &m)
            }
            Err(e) => HttpResponse::error(500, "CONSOLE_ERROR", &e.to_string()),
        }
    }

}
