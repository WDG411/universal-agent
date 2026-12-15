//! Extended Model Catalog domain operations:
//! - `ModelReferenceGuard`: blocks deleting/disabling models referenced by `model_catalog.role_bindings`
//!   or `knowledge.bases` (embedding / rerank).
//! - `ModelPatch` + `patch_user_model`: partial updates that only touch non-`None` columns and
//!   atomically increment `model_catalog.revision`.
//! - Quota accounting (`record_model_quota_usage`, `mark_quota_exhausted`).
//! - SSRF-guarded upstream connection probe (`test_platform_connection`).
//! Pure std, rustc 1.63.0 compatible, aligned with `deploy/migrations/001_schema.sql`.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use tokio_postgres::types::ToSql;

use crate::infra::ssrf::validate_outbound_url;
use crate::json::{json_string, parse_json};
use crate::pg::{PgClient, PgRow};
use crate::pg_stores::{UserModel, ALLOWED_MODEL_KINDS};

fn probe_http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .pool_idle_timeout(Duration::from_secs(60))
            .pool_max_idle_per_host(8)
            .tcp_keepalive(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("failed to initialize probe reqwest client")
    })
}

// ============================================================================
// 1. ModelReferenceGuard
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelReference {
    pub source: String,
    pub target_name: String,
}

/// Guard preventing deletion or disabling of a model while active references exist.
pub struct ModelReferenceGuard;

const REFERENCE_CHECK_SQL: &str =
    "SELECT 'role_binding'::text AS ref_source, role::text AS ref_name \
     FROM model_catalog.role_bindings \
     WHERE user_id = $1 AND model_id = $2 \
     UNION ALL \
     SELECT 'knowledge_base_embedding'::text AS ref_source, name::text AS ref_name \
     FROM knowledge.bases \
     WHERE user_id = $1 AND embedding_model = $2 \
     UNION ALL \
     SELECT 'knowledge_base_rerank'::text AS ref_source, name::text AS ref_name \
     FROM knowledge.bases \
     WHERE user_id = $1 AND rerank_model = $2";

impl ModelReferenceGuard {
    /// Checks `model_catalog.role_bindings` and `knowledge.bases` (`embedding_model` / `rerank_model`).
    /// Returns `Err("MODEL_IN_USE: ...")` if any reference exists, or `Ok(())` when safe.
    pub async fn check_can_delete_or_disable(
        pg: &PgClient,
        user_id: &str,
        model_id: &str,
    ) -> Result<(), String> {
        let uid = parse_pg_user_id(user_id)?;
        let mid = model_id.trim();
        if mid.is_empty() {
            return Err("INVALID_INPUT: model_id cannot be empty".to_string());
        }
        let rows = pg.query_params(REFERENCE_CHECK_SQL, &[&uid, &mid]).await?;
        if rows.is_empty() {
            return Ok(());
        }
        let refs: Vec<ModelReference> = rows
            .iter()
            .map(|r| ModelReference {
                source: r.get_str("ref_source"),
                target_name: r.get_str("ref_name"),
            })
            .collect();
        Err(format_model_in_use_error(&refs))
    }
}

pub fn format_model_in_use_error(refs: &[ModelReference]) -> String {
    let details: Vec<String> = refs
        .iter()
        .map(|r| format!("{}:{}", r.source, r.target_name))
        .collect();
    format!("MODEL_IN_USE: referenced by [{}]", details.join(", "))
}

// ============================================================================
// 2. Partial Model Update (`ModelPatch`) + Atomic Revision Bump
// ============================================================================

/// Partial update payload for `model_catalog.models` (all fields `Option<...>`).
/// Only non-`None` fields are written to PostgreSQL, preventing `{id, enabled}` toggles
/// from overwriting `display_name` / `upstream_name` / `platform_id` with empty strings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModelPatch {
    pub id: Option<String>,
    pub display_name: Option<String>,
    pub upstream_name: Option<String>,
    pub platform_id: Option<String>,
    pub kind: Option<String>,
    pub enabled: Option<bool>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
    pub disable_thinking: Option<bool>,
    pub dimensions: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PatchedModelResult {
    pub model: UserModel,
    pub revision: u64,
}

struct ValidatedModelPatch {
    uid: i64,
    model_id: String,
    display_name: Option<String>,
    upstream_name: Option<String>,
    platform_id: Option<String>,
    kind: Option<String>,
    enabled: Option<bool>,
    temperature: Option<f64>,
    max_tokens: Option<i32>,
    disable_thinking: Option<bool>,
    dimensions: Option<i32>,
    sql: String,
}

fn prepare_patch_user_model(user_id: &str, patch: &ModelPatch) -> Result<ValidatedModelPatch, String> {
    let uid = parse_pg_user_id(user_id)?;
    let model_id = patch
        .id
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "INVALID_INPUT: patch.id is required".to_string())?
        .to_string();

    let mut set_clauses: Vec<String> = Vec::new();
    let mut next_param = 1usize;

    let display_name = if let Some(ref name) = patch.display_name {
        let t = name.trim();
        if t.is_empty() {
            return Err("INVALID_MODEL: display_name cannot be blank".to_string());
        }
        set_clauses.push(format!("display_name = ${}", next_param));
        next_param += 1;
        Some(t.to_string())
    } else {
        None
    };

    let upstream_name = if let Some(ref upstream) = patch.upstream_name {
        let t = upstream.trim();
        if t.is_empty() {
            return Err("INVALID_MODEL: upstream_name cannot be blank".to_string());
        }
        set_clauses.push(format!("upstream_name = ${}", next_param));
        next_param += 1;
        Some(t.to_string())
    } else {
        None
    };

    let platform_id = if let Some(ref pid) = patch.platform_id {
        let t = pid.trim();
        if t.is_empty() {
            return Err("INVALID_MODEL: platform_id cannot be blank".to_string());
        }
        set_clauses.push(format!("platform_id = ${}::uuid", next_param));
        next_param += 1;
        Some(t.to_string())
    } else {
        None
    };

    let kind = if let Some(ref kind) = patch.kind {
        let k = kind.trim().to_ascii_lowercase();
        if !ALLOWED_MODEL_KINDS.contains(&k.as_str()) {
            return Err(format!("INVALID_MODEL: unsupported kind '{}'", k));
        }
        set_clauses.push(format!("kind = ${}", next_param));
        next_param += 1;
        Some(k)
    } else {
        None
    };

    let enabled = if let Some(enabled) = patch.enabled {
        set_clauses.push(format!("enabled = ${}", next_param));
        next_param += 1;
        Some(enabled)
    } else {
        None
    };

    let temperature = if let Some(temp) = patch.temperature {
        if !temp.is_finite() || !(0.0..=2.0).contains(&temp) {
            return Err("INVALID_MODEL: temperature must be between 0 and 2".to_string());
        }
        set_clauses.push(format!("temperature = ${}", next_param));
        next_param += 1;
        Some(temp)
    } else {
        None
    };

    let max_tokens = if let Some(mt) = patch.max_tokens {
        if mt == 0 {
            return Err("INVALID_MODEL: max_tokens must be > 0".to_string());
        }
        let mt_i32 = i32::try_from(mt)
            .map_err(|_| "INVALID_MODEL: max_tokens overflow".to_string())?;
        set_clauses.push(format!("max_tokens = ${}", next_param));
        next_param += 1;
        Some(mt_i32)
    } else {
        None
    };

    let disable_thinking = if let Some(dt) = patch.disable_thinking {
        set_clauses.push(format!("disable_thinking = ${}", next_param));
        next_param += 1;
        Some(dt)
    } else {
        None
    };

    let dimensions = if let Some(dims) = patch.dimensions {
        if dims == 0 {
            return Err("INVALID_MODEL: dimensions must be > 0".to_string());
        }
        let dims_i32 = i32::try_from(dims)
            .map_err(|_| "INVALID_MODEL: dimensions overflow".to_string())?;
        set_clauses.push(format!("dimensions = ${}", next_param));
        next_param += 1;
        Some(dims_i32)
    } else {
        None
    };

    if set_clauses.is_empty() {
        return Err("INVALID_INPUT: ModelPatch has no fields to update".to_string());
    }

    let model_id_idx = next_param;
    let uid_idx = next_param + 1;
    let sql = format!(
        "WITH upd AS (\
            UPDATE model_catalog.models \
            SET {} \
            WHERE id = ${} AND user_id = ${} \
            RETURNING id, user_id::text AS user_id, display_name, upstream_name, \
                      platform_id::text AS platform_id, kind, enabled, temperature, \
                      max_tokens, disable_thinking, dimensions, \
                      EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
                      EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch\
        ), rev AS (\
            INSERT INTO model_catalog.revision (user_id, version, updated_at) \
            SELECT ${}, 1, now() FROM upd \
            ON CONFLICT (user_id) DO UPDATE \
                SET version = model_catalog.revision.version + 1, updated_at = now() \
            RETURNING version\
        ) \
        SELECT upd.*, COALESCE((SELECT version FROM rev LIMIT 1), 0) AS catalog_revision FROM upd",
        set_clauses.join(", "),
        model_id_idx,
        uid_idx,
        uid_idx,
    );

    Ok(ValidatedModelPatch {
        uid,
        model_id,
        display_name,
        upstream_name,
        platform_id,
        kind,
        enabled,
        temperature,
        max_tokens,
        disable_thinking,
        dimensions,
        sql,
    })
}

/// Apply a partial update to `model_catalog.models` and atomically bump `model_catalog.revision`.
pub async fn patch_user_model(
    pg: &PgClient,
    user_id: &str,
    patch: &ModelPatch,
) -> Result<PatchedModelResult, String> {
    let p = prepare_patch_user_model(user_id, patch)?;
    let mut params: Vec<&(dyn ToSql + Sync)> = Vec::new();
    if let Some(ref v) = p.display_name {
        params.push(v);
    }
    if let Some(ref v) = p.upstream_name {
        params.push(v);
    }
    if let Some(ref v) = p.platform_id {
        params.push(v);
    }
    if let Some(ref v) = p.kind {
        params.push(v);
    }
    if let Some(ref v) = p.enabled {
        params.push(v);
    }
    if let Some(ref v) = p.temperature {
        params.push(v);
    }
    if let Some(ref v) = p.max_tokens {
        params.push(v);
    }
    if let Some(ref v) = p.disable_thinking {
        params.push(v);
    }
    if let Some(ref v) = p.dimensions {
        params.push(v);
    }
    params.push(&p.model_id);
    params.push(&p.uid);

    let rows = pg.query_params(&p.sql, &params).await?;
    let row = rows
        .first()
        .ok_or_else(|| "MODEL_NOT_FOUND".to_string())?;
    let model = row_to_user_model(row);
    let revision = row.get_u64("catalog_revision").unwrap_or(0);
    Ok(PatchedModelResult { model, revision })
}

fn row_to_user_model(r: &PgRow) -> UserModel {
    UserModel {
        id: r.get_str("id"),
        user_id: r.get_str("user_id"),
        display_name: r.get_str("display_name"),
        upstream_name: r.get_str("upstream_name"),
        platform_id: r.get_str("platform_id"),
        kind: r.get_str("kind"),
        enabled: r.get_bool("enabled"),
        temperature: r.get_f64("temperature"),
        max_tokens: r.get_u64("max_tokens").map(|v| v as u32),
        disable_thinking: r.get_bool("disable_thinking"),
        dimensions: r.get_u64("dimensions").map(|v| v as u32),
        created_at: r.get_u64("created_epoch").unwrap_or(0),
        updated_at: r.get_u64("updated_epoch").unwrap_or(0),
    }
}

// ============================================================================
// 3. Quota Accounting (`quota_used`, `quota_exhausted`)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelQuotaSnapshot {
    pub model_id: String,
    pub quota_total: Option<u64>,
    pub quota_used: u64,
    pub quota_exhausted: bool,
}

const RECORD_QUOTA_USAGE_SQL: &str =
    "UPDATE model_catalog.models \
     SET quota_used = quota_used + $1, \
         quota_exhausted = CASE \
             WHEN quota_total IS NOT NULL AND (quota_used + $1) >= quota_total THEN true \
             ELSE quota_exhausted \
         END \
     WHERE user_id = $2 AND id = $3 \
     RETURNING id, quota_total, quota_used, quota_exhausted";

const MARK_QUOTA_EXHAUSTED_SQL: &str =
    "UPDATE model_catalog.models \
     SET quota_exhausted = true \
     WHERE user_id = $1 AND id = $2 \
     RETURNING id";

/// Atomically add `tokens_delta` to `model_catalog.models.quota_used` and auto-mark
/// `quota_exhausted = true` when `quota_total` is configured and reached.
pub async fn record_model_quota_usage(
    pg: &PgClient,
    user_id: &str,
    model_id: &str,
    tokens_delta: u64,
) -> Result<ModelQuotaSnapshot, String> {
    let uid = parse_pg_user_id(user_id)?;
    let mid = model_id.trim();
    if mid.is_empty() {
        return Err("INVALID_INPUT: model_id cannot be empty".to_string());
    }
    let delta_i64 = i64::try_from(tokens_delta)
        .map_err(|_| "INVALID_INPUT: tokens_delta overflow".to_string())?;
    let rows = pg
        .query_params(RECORD_QUOTA_USAGE_SQL, &[&delta_i64, &uid, &mid])
        .await?;
    let row = rows
        .first()
        .ok_or_else(|| "MODEL_NOT_FOUND".to_string())?;
    Ok(ModelQuotaSnapshot {
        model_id: row.get_str("id"),
        quota_total: row.get_u64("quota_total"),
        quota_used: row.get_u64("quota_used").unwrap_or(0),
        quota_exhausted: row.get_bool("quota_exhausted"),
    })
}

/// Immediately mark a model's quota as exhausted (e.g. on DashScope `403 AllocationQuota.FreeTierOnly`).
pub async fn mark_quota_exhausted(
    pg: &PgClient,
    user_id: &str,
    model_id: &str,
) -> Result<(), String> {
    let uid = parse_pg_user_id(user_id)?;
    let mid = model_id.trim();
    if mid.is_empty() {
        return Err("INVALID_INPUT: model_id cannot be empty".to_string());
    }
    let rows = pg
        .query_params(MARK_QUOTA_EXHAUSTED_SQL, &[&uid, &mid])
        .await?;
    if rows.is_empty() {
        return Err("MODEL_NOT_FOUND".to_string());
    }
    Ok(())
}

// ============================================================================
// 4. SSRF-Guarded Platform / Model Connection Probe
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionProbeResult {
    pub ok: bool,
    pub latency_ms: u64,
    pub upstream_status: u16,
    pub message: String,
    pub probed_url: String,
}

/// Probe an upstream platform or specific model after validating `base_url` with `validate_outbound_url`.
/// Uses strict SSRF defaults (`allow_local_ollama = false`).
pub async fn test_platform_connection(
    base_url: &str,
    api_key: Option<&str>,
    upstream_model: Option<&str>,
) -> Result<ConnectionProbeResult, String> {
    test_platform_connection_with_options(base_url, api_key, upstream_model, false).await
}

/// Probe an upstream platform or specific model with explicit `allow_local_ollama` control.
/// - When `upstream_model` is `Some(non_empty)`, sends a 1-token `POST /chat/completions` probe.
/// - Otherwise sends a lightweight `GET /models` probe.
/// - Redirects are disabled (`--max-redirs 0`) to prevent 3xx SSRF bypasses.
pub async fn test_platform_connection_with_options(
    base_url: &str,
    api_key: Option<&str>,
    upstream_model: Option<&str>,
    allow_local_ollama: bool,
) -> Result<ConnectionProbeResult, String> {
    let validated = validate_outbound_url(base_url, allow_local_ollama)?;
    let base = validated.trim_end_matches('/');

    let model_opt = upstream_model.map(|s| s.trim()).filter(|s| !s.is_empty());
    let (probed_url, post_body) = match model_opt {
        Some(model) => {
            let url = if base.ends_with("/chat/completions") {
                base.to_string()
            } else {
                format!("{}/chat/completions", base)
            };
            let body = format!(
                r#"{{"model":{},"messages":[{{"role":"user","content":"ping"}}],"max_tokens":1,"stream":false}}"#,
                json_string(model)
            );
            (url, Some(body))
        }
        None => {
            let url = if base.ends_with("/models") {
                base.to_string()
            } else {
                format!("{}/models", base)
            };
            (url, None)
        }
    };

    let started = Instant::now();
    let mut req_builder = if post_body.is_some() {
        probe_http_client()
            .post(&probed_url)
            .header("Content-Type", "application/json")
    } else {
        probe_http_client().get(&probed_url)
    }
    .timeout(Duration::from_secs(15));

    if let Some(key) = api_key.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        req_builder = req_builder.header("Authorization", format!("Bearer {}", key));
    }

    if let Some(body) = post_body {
        req_builder = req_builder.body(body);
    }

    let resp = match req_builder.send().await {
        Ok(r) => r,
        Err(e) => {
            let latency_ms = started.elapsed().as_millis() as u64;
            let err_msg = e.to_string();
            return Ok(ConnectionProbeResult {
                ok: false,
                latency_ms,
                upstream_status: 0,
                message: if err_msg.trim().is_empty() {
                    "连接上游失败".to_string()
                } else {
                    err_msg
                },
                probed_url,
            });
        }
    };

    let status_code = resp.status().as_u16();
    let body_part = resp.text().await.unwrap_or_default();
    let latency_ms = started.elapsed().as_millis() as u64;

    let ok = (200..300).contains(&status_code);
    let message = if ok {
        "连接正常".to_string()
    } else {
        extract_upstream_error_message(&body_part, status_code)
    };

    Ok(ConnectionProbeResult {
        ok,
        latency_ms,
        upstream_status: status_code,
        message,
        probed_url,
    })
}

#[cfg(test)]
fn split_curl_body_and_status(stdout: &str) -> (&str, u16) {
    let trimmed = stdout.trim_end_matches(&['\r', '\n'][..]);
    match trimmed.rsplit_once('\n') {
        Some((body, code_str)) => (body, code_str.trim().parse::<u16>().unwrap_or(0)),
        None => ("", trimmed.trim().parse::<u16>().unwrap_or(0)),
    }
}

fn extract_upstream_error_message(body: &str, status_code: u16) -> String {
    if let Ok(val) = parse_json(body.trim()) {
        if let Some(msg) = val.get("error").and_then(|e| e.get_str("message")) {
            return format!("HTTP {}: {}", status_code, msg);
        }
        if let Some(msg) = val.get_str("message") {
            return format!("HTTP {}: {}", status_code, msg);
        }
    }
    let snippet: String = body.trim().chars().take(200).collect();
    if snippet.is_empty() {
        format!("HTTP {}", status_code)
    } else {
        format!("HTTP {}: {}", status_code, snippet)
    }
}

fn parse_pg_user_id(user_id: &str) -> Result<i64, String> {
    user_id
        .trim()
        .parse::<i64>()
        .map_err(|_| format!("INVALID_INPUT: invalid bigint user_id '{}'", user_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_guard_sql_checks_role_bindings_and_knowledge_bases() {
        assert!(REFERENCE_CHECK_SQL.contains("FROM model_catalog.role_bindings"));
        assert!(REFERENCE_CHECK_SQL.contains("FROM knowledge.bases"));
        assert!(REFERENCE_CHECK_SQL.contains("embedding_model = $2"));
        assert!(REFERENCE_CHECK_SQL.contains("rerank_model = $2"));

        let err = format_model_in_use_error(&[
            ModelReference {
                source: "role_binding".to_string(),
                target_name: "embedding".to_string(),
            },
            ModelReference {
                source: "knowledge_base_embedding".to_string(),
                target_name: "研发文档库".to_string(),
            },
        ]);
        assert!(err.starts_with("MODEL_IN_USE:"));
        assert!(err.contains("role_binding:embedding"));
        assert!(err.contains("knowledge_base_embedding:研发文档库"));
    }

    #[test]
    fn partial_model_patch_only_updates_provided_fields_and_bumps_revision() {
        // Toggle enabled only — must NOT touch display_name, upstream_name, platform_id, kind.
        let toggle_patch = ModelPatch {
            id: Some("mdl_chat_1".to_string()),
            enabled: Some(false),
            ..ModelPatch::default()
        };
        let p1 = prepare_patch_user_model("42", &toggle_patch).unwrap();
        assert!(p1.sql.contains("SET enabled = $1 WHERE id = $2 AND user_id = $3"));
        assert_eq!(p1.enabled, Some(false));
        assert_eq!(p1.model_id, "mdl_chat_1");
        assert_eq!(p1.uid, 42);
        assert!(!p1.sql.contains("display_name ="));
        assert!(!p1.sql.contains("upstream_name ="));
        assert!(!p1.sql.contains("platform_id ="));
        assert!(!p1.sql.contains("kind ="));
        assert!(p1.sql.contains("INSERT INTO model_catalog.revision"));
        assert!(p1.sql.contains("model_catalog.revision.version + 1"));

        // Multi-field patch validates and emits only provided columns.
        let multi_patch = ModelPatch {
            id: Some("mdl_chat_1".to_string()),
            display_name: Some("DeepSeek V3".to_string()),
            temperature: Some(0.6),
            disable_thinking: Some(true),
            ..ModelPatch::default()
        };
        let p2 = prepare_patch_user_model("42", &multi_patch).unwrap();
        assert!(p2.sql.contains("display_name = $1"));
        assert!(p2.sql.contains("temperature = $2"));
        assert!(p2.sql.contains("disable_thinking = $3"));
        assert!(p2.sql.contains("WHERE id = $4 AND user_id = $5"));
        assert!(!p2.sql.contains("upstream_name ="));
        assert_eq!(p2.display_name.as_deref(), Some("DeepSeek V3"));
        assert_eq!(p2.temperature, Some(0.6));
        assert_eq!(p2.disable_thinking, Some(true));

        // Invalid patches rejected
        assert!(prepare_patch_user_model("42", &ModelPatch::default()).is_err());
        assert!(prepare_patch_user_model(
            "42",
            &ModelPatch {
                id: Some("mdl_1".to_string()),
                ..ModelPatch::default()
            }
        )
        .is_err());
        assert!(prepare_patch_user_model(
            "42",
            &ModelPatch {
                id: Some("mdl_1".to_string()),
                display_name: Some("   ".to_string()),
                ..ModelPatch::default()
            }
        )
        .is_err());
        assert!(prepare_patch_user_model(
            "42",
            &ModelPatch {
                id: Some("mdl_1".to_string()),
                temperature: Some(2.5),
                ..ModelPatch::default()
            }
        )
        .is_err());
        assert!(prepare_patch_user_model(
            "42",
            &ModelPatch {
                id: Some("mdl_1".to_string()),
                kind: Some("invalid_kind".to_string()),
                ..ModelPatch::default()
            }
        )
        .is_err());
    }

    #[test]
    fn quota_sql_builders_align_with_schema() {
        assert!(RECORD_QUOTA_USAGE_SQL.contains("UPDATE model_catalog.models"));
        assert!(RECORD_QUOTA_USAGE_SQL.contains("quota_used = quota_used + $1"));
        assert!(RECORD_QUOTA_USAGE_SQL
            .contains("quota_total IS NOT NULL AND (quota_used + $1) >= quota_total"));
        assert!(RECORD_QUOTA_USAGE_SQL.contains("WHERE user_id = $2 AND id = $3"));

        assert!(MARK_QUOTA_EXHAUSTED_SQL.contains("SET quota_exhausted = true"));
        assert!(MARK_QUOTA_EXHAUSTED_SQL.contains("WHERE user_id = $1 AND id = $2"));
    }

    #[tokio::test]
    async fn test_platform_connection_blocks_ssrf_before_network() {
        assert!(test_platform_connection("http://169.254.169.254/latest", None, None)
            .await
            .is_err());
        assert!(test_platform_connection("http://127.0.0.1:11434/v1", None, None)
            .await
            .is_err());
        assert!(test_platform_connection("http://10.0.0.1/v1", Some("sk-x"), Some("gpt"))
            .await
            .is_err());
        assert!(test_platform_connection("file:///etc/passwd", None, None)
            .await
            .is_err());
    }

    #[test]
    fn parses_curl_status_and_upstream_error_json() {
        let (body, code) = split_curl_body_and_status("{\"error\":{\"message\":\"Invalid API key\"}}\n401\n");
        assert_eq!(code, 401);
        assert_eq!(
            extract_upstream_error_message(body, code),
            "HTTP 401: Invalid API key"
        );
    }
}
