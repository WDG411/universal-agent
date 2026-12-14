//! Model catalog, platform provider, and encrypted credential handlers for [`GatewayApp`].

use crate::auth::{AuthService, Role};
use crate::console::ConsoleError;
use crate::crypto::{parse_client_pubkey_header, wrap_optional_secret};
use crate::http::{format_unix_iso, GatewayApp, HttpRequest, HttpResponse};
use crate::infra::ssrf::{normalize_provider_base_url, validate_outbound_url};
use crate::json::{json_opt_string, json_string, parse_json};
use crate::modules::models_ext::{self, ModelPatch, ModelReferenceGuard};
use crate::pg_stores::ALLOWED_ROLES;

impl GatewayApp {
    pub(crate) fn user_model_web_json(
        m: &crate::pg_stores::UserModel,
        platform_map: &std::collections::BTreeMap<String, crate::pg_stores::ModelPlatform>,
    ) -> String {
        let provider_label = platform_map
            .get(&m.platform_id)
            .map(|p| p.name.as_str())
            .unwrap_or("custom");
        let updated_iso = format_unix_iso(m.updated_at);
        format!(
            r#"{{"id":{},"name":{},"display_name":{},"label":{},"upstream_name":{},"platform_id":{},"provider":{},"kind":{},"is_free":false,"enabled":{},"context_window":128000,"supports_voice":false,"updated_at":{}}}"#,
            json_string(&m.id),
            json_string(&m.display_name),
            json_string(&m.display_name),
            json_string(&m.display_name),
            json_string(&m.upstream_name),
            json_string(&m.platform_id),
            json_string(provider_label),
            json_string(&m.kind),
            m.enabled,
            json_string(&updated_iso),
        )
    }

    pub(crate) async fn handle_list_models(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let platforms = self
            .model_catalog
            .list_platforms(&principal.user_id)
            .await
            .unwrap_or_default();
        let pmap: std::collections::BTreeMap<_, _> =
            platforms.into_iter().map(|p| (p.id.clone(), p)).collect();
        let items: Vec<String> = self
            .model_catalog
            .list_models(&principal.user_id, false)
            .await
            .unwrap_or_default()
            .iter()
            .filter(|m| m.kind == "chat")
            .map(|m| Self::user_model_web_json(m, &pmap))
            .collect();
        HttpResponse::json(200, format!("[{}]", items.join(",")))
    }

    pub(crate) async fn handle_admin_list_models(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if AuthService::require_role(&principal, Role::Admin).is_err() {
            return HttpResponse::error(403, "FORBIDDEN", "admin role required");
        }
        let platforms = self
            .model_catalog
            .list_platforms(&principal.user_id)
            .await
            .unwrap_or_default();
        let pmap: std::collections::BTreeMap<_, _> =
            platforms.into_iter().map(|p| (p.id.clone(), p)).collect();
        let items: Vec<String> = self
            .model_catalog
            .list_models(&principal.user_id, true)
            .await
            .unwrap_or_default()
            .iter()
            .map(|m| Self::user_model_web_json(m, &pmap))
            .collect();
        HttpResponse::json(200, format!("[{}]", items.join(",")))
    }

    pub(crate) async fn handle_admin_toggle_model(&self, req: &HttpRequest, model_id: &str) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let enabled = json.get_bool("enabled").unwrap_or(true);
        let platforms = self
            .model_catalog
            .list_platforms(&principal.user_id)
            .await
            .unwrap_or_default();
        let pmap: std::collections::BTreeMap<_, _> =
            platforms.into_iter().map(|p| (p.id.clone(), p)).collect();
        match self
            .model_catalog
            .set_model_enabled(&principal.user_id, model_id, enabled)
            .await
        {
            Ok(m) => HttpResponse::json(200, Self::user_model_web_json(&m, &pmap)),
            Err(e) => HttpResponse::error(404, "MODEL_NOT_FOUND", &e),
        }
    }

    pub(crate) async fn handle_models_console_list(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let include_secrets = req.path.contains("include_secrets=true");
        let pubkey_opt = if include_secrets {
            match parse_client_pubkey_header(req.header("x-client-pubkey")) {
                Ok(pk) => pk,
                Err(e) => return HttpResponse::error(400, "INVALID_CLIENT_PUBKEY", &e.to_string()),
            }
        } else {
            None
        };

        let platforms = match self.model_catalog.list_platforms(&principal.user_id).await {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let models = match self.model_catalog.list_models(&principal.user_id, true).await {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let bindings = self
            .model_catalog
            .list_role_bindings(&principal.user_id)
            .await
            .unwrap_or_default();
        let binding_map: std::collections::BTreeMap<String, String> = bindings
            .into_iter()
            .map(|b| (b.role, b.model_id))
            .collect();

        let platform_rows: Vec<String> = platforms
            .iter()
            .map(|p| {
                let sealed_key: Option<String> = if include_secrets {
                    if let (Some(ref pk), Ok(Some(plain))) = (
                        pubkey_opt.as_ref(),
                        self.model_catalog.decrypt_platform_key(p),
                    ) {
                        wrap_optional_secret(self.auth.cipher().as_ref(), Some(pk), &plain)
                            .ok()
                            .flatten()
                    } else {
                        None
                    }
                } else {
                    None
                };
                format!(
                    r#"{{"id":{},"name":{},"provider":{},"base_url":{},"has_api_key":{},"api_key":{}}}"#,
                    json_string(&p.id),
                    json_string(&p.name),
                    json_string(&p.provider),
                    json_opt_string(p.base_url.as_deref()),
                    p.has_api_key,
                    json_opt_string(sealed_key.as_deref()),
                )
            })
            .collect();

        let model_rows: Vec<String> = models
            .iter()
            .map(|m| {
                let temp_s = m
                    .temperature
                    .map(|v| format!("{}", v))
                    .unwrap_or_else(|| "null".to_string());
                let mt_s = m
                    .max_tokens
                    .map(|v| format!("{}", v))
                    .unwrap_or_else(|| "null".to_string());
                let dim_s = m
                    .dimensions
                    .map(|v| format!("{}", v))
                    .unwrap_or_else(|| "null".to_string());
                format!(
                    r#"{{"id":{},"display_name":{},"upstream_name":{},"platform_id":{},"kind":{},"enabled":{},"temperature":{},"max_tokens":{},"disable_thinking":{},"dimensions":{},"quota_used":0,"quota_exhausted":false}}"#,
                    json_string(&m.id),
                    json_string(&m.display_name),
                    json_string(&m.upstream_name),
                    json_string(&m.platform_id),
                    json_string(&m.kind),
                    m.enabled,
                    temp_s,
                    mt_s,
                    m.disable_thinking,
                    dim_s,
                )
            })
            .collect();

        let role_rows: Vec<String> = ALLOWED_ROLES
            .iter()
            .map(|(role, label, kind, group)| {
                let bound = binding_map.get(*role).map(|s| s.as_str()).unwrap_or("");
                format!(
                    r#"{{"role":{},"label":{},"kind":{},"group":{},"model_id":{}}}"#,
                    json_string(role),
                    json_string(label),
                    json_string(kind),
                    json_string(group),
                    json_string(bound),
                )
            })
            .collect();

        let providers_json = concat!(
            r#"{"name":"deepseek","label":"DeepSeek","kinds":["chat"],"requires_api_key":true,"default_base_url":"https://api.deepseek.com/v1"},"#,
            r#"{"name":"dashscope","label":"阿里百炼 (DashScope)","kinds":["chat","embedding","rerank","asr","tts"],"requires_api_key":true,"default_base_url":"https://dashscope.aliyuncs.com/compatible-mode/v1"},"#,
            r#"{"name":"openai","label":"OpenAI","kinds":["chat","embedding","vision"],"requires_api_key":true,"default_base_url":"https://api.openai.com/v1"},"#,
            r#"{"name":"ollama","label":"Ollama 本地模型","kinds":["chat","embedding"],"requires_api_key":false,"default_base_url":"http://127.0.0.1:11434/v1"},"#,
            r#"{"name":"custom","label":"自定义 OpenAI 兼容平台","kinds":["chat","embedding","rerank","vision"],"requires_api_key":true,"default_base_url":""}"#
        );

        HttpResponse::json(
            200,
            format!(
                r#"{{"can_manage":true,"models":[{}],"platforms":[{}],"providers":[{}],"roles":[{}]}}"#,
                model_rows.join(","),
                platform_rows.join(","),
                providers_json,
                role_rows.join(","),
            ),
        )
    }

    pub(crate) async fn handle_meta_models(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let models = self
            .model_catalog
            .list_models(&principal.user_id, false)
            .await
            .unwrap_or_default();
        let bindings = self
            .model_catalog
            .list_role_bindings(&principal.user_id)
            .await
            .unwrap_or_default();
        let binding_map: std::collections::BTreeMap<String, String> = bindings
            .into_iter()
            .map(|b| (b.role, b.model_id))
            .collect();

        let ids: Vec<String> = models
            .iter()
            .filter(|m| m.kind == "chat")
            .map(|m| json_string(&m.id))
            .collect();
        let labels: Vec<String> = models
            .iter()
            .map(|m| format!("{}:{}", json_string(&m.id), json_string(&m.display_name)))
            .collect();
        let roles_kv: Vec<String> = binding_map
            .iter()
            .map(|(k, v)| format!("{}:{}", json_string(k), json_string(v)))
            .collect();
        let role_options: Vec<String> = ALLOWED_ROLES
            .iter()
            .filter(|(role, _, _, _)| *role != "chunking_advisor" && *role != "document_repair")
            .map(|(role, label, kind, group)| {
                let bound = binding_map.get(*role).map(|s| s.as_str()).unwrap_or("");
                let kind_ids: Vec<String> = models
                    .iter()
                    .filter(|m| m.kind == *kind)
                    .map(|m| json_string(&m.id))
                    .collect();
                format!(
                    r#"{{"role":{},"label":{},"kind":{},"group":{},"default_model":{},"models":[{}]}}"#,
                    json_string(role),
                    json_string(label),
                    json_string(kind),
                    json_string(group),
                    json_string(bound),
                    kind_ids.join(","),
                )
            })
            .collect();

        HttpResponse::json(
            200,
            format!(
                r#"{{"loaded_models":[{}],"roles":{{{}}},"role_options":[{}],"model_labels":{{{}}}}}"#,
                ids.join(","),
                roles_kv.join(","),
                role_options.join(","),
                labels.join(","),
            ),
        )
    }

    pub(crate) async fn handle_platform_create(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let name = json.get_str("name").unwrap_or("");
        let provider = json.get_str("provider").unwrap_or("custom");
        let base_url = json.get_str("base_url").map(|s| s.trim()).filter(|s| !s.is_empty());
        let validated_url = if let Some(raw_url) = base_url {
            let norm = match normalize_provider_base_url(provider, Some(raw_url)) {
                Ok(u) => u,
                Err(e) => return HttpResponse::error(400, "INVALID_BASE_URL", &e),
            };
            let allow_local = provider.eq_ignore_ascii_case("ollama");
            match validate_outbound_url(&norm, allow_local) {
                Ok(u) => Some(u),
                Err(e) => return HttpResponse::error(400, "INVALID_BASE_URL", &e),
            }
        } else {
            None
        };
        let api_key = json.get_str("api_key");
        match self
            .model_catalog
            .create_platform(
                &principal.user_id,
                name,
                provider,
                validated_url.as_deref(),
                api_key,
            )
            .await
        {
            Ok(p) => HttpResponse::json(
                201,
                format!(
                    r#"{{"ok":true,"id":{},"name":{},"provider":{},"base_url":{},"has_api_key":{}}}"#,
                    json_string(&p.id),
                    json_string(&p.name),
                    json_string(&p.provider),
                    json_opt_string(p.base_url.as_deref()),
                    p.has_api_key,
                ),
            ),
            Err(e) => HttpResponse::error(400, "INVALID_PLATFORM", &e),
        }
    }

    pub(crate) async fn handle_platform_update(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let id = json.get_str("id").unwrap_or("");
        let name = json.get_str("name").unwrap_or("");
        let provider = json.get_str("provider").unwrap_or("custom");
        let base_url = json.get_str("base_url").map(|s| s.trim()).filter(|s| !s.is_empty());
        let validated_url = if let Some(raw_url) = base_url {
            let norm = match normalize_provider_base_url(provider, Some(raw_url)) {
                Ok(u) => u,
                Err(e) => return HttpResponse::error(400, "INVALID_BASE_URL", &e),
            };
            let allow_local = provider.eq_ignore_ascii_case("ollama");
            match validate_outbound_url(&norm, allow_local) {
                Ok(u) => Some(u),
                Err(e) => return HttpResponse::error(400, "INVALID_BASE_URL", &e),
            }
        } else {
            None
        };
        let api_key_update = match json.get("api_key") {
            None => None,
            Some(crate::json::JsonValue::Null) => Some(None),
            Some(v) => Some(v.as_str()),
        };
        match self
            .model_catalog
            .update_platform(
                &principal.user_id,
                id,
                name,
                provider,
                validated_url.as_deref(),
                api_key_update,
            )
            .await
        {
            Ok(p) => HttpResponse::json(
                200,
                format!(
                    r#"{{"ok":true,"reindex_documents":0,"id":{},"name":{},"provider":{},"base_url":{},"has_api_key":{}}}"#,
                    json_string(&p.id),
                    json_string(&p.name),
                    json_string(&p.provider),
                    json_opt_string(p.base_url.as_deref()),
                    p.has_api_key,
                ),
            ),
            Err(e) => HttpResponse::error(400, "INVALID_PLATFORM", &e),
        }
    }

    pub(crate) async fn handle_platform_delete(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let id = json.get_str("id").unwrap_or("");
        match self.model_catalog.delete_platform(&principal.user_id, id).await {
            Ok(()) => HttpResponse::json(200, r#"{"ok":true}"#.to_string()),
            Err(e) => HttpResponse::error(404, "PLATFORM_NOT_FOUND", &e),
        }
    }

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
