//! Aliyun Bailian (DashScope) free-quota catalog import, remote quota/pricing query,
//! and local voice-profile cleanup handlers.
//!
//! Pure standard library (zero external crates, rustc 1.63.0 compatible).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;
use std::time::Duration;

use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::infra::ssrf::validate_outbound_url;
use crate::json::{json_opt_string, json_opt_u64, json_string, parse_json, JsonValue};

#[derive(Debug, Clone, Copy)]
pub struct BailianModelPreset {
    pub upstream_name: &'static str,
    pub kind: &'static str,
    pub dimensions: Option<u32>,
}

const CHAT_MODELS: &[&str] = &[
    // 大语言模型（26）
    "gui-plus",
    "qwen4-max",
    "qwen-mt-lite",
    "qwen3.7-plus",
    "tongyi-intent-detect-v3",
    "qwen3-vl-plus",
    "qwen-mt-flash",
    "tongyi-xiaomi-analysis-flash",
    "glm-5.4",
    "kimi-k3.1-pro",
    "qwen-mt-plus",
    "deepseek-v4-pro-0813",
    "glm-5.3",
    "MiniMax-M2.5",
    "qwen-plus-character",
    "qwen-flash-character",
    "tongyi-xiaomi-analysis-pro",
    "qwen3.8-27b",
    "qwen3.5-35b-a3b",
    "deepseek-v4.1-flash",
    "qwen3.5-ocr",
    "qwen4-35b-a3b",
    "qwen3.8-flash",
    "qwen-vl-ocr",
    "qwen3.8-2.4t-a95b",
    "qwen3.8-max",
    // 多模态模型（5）
    "qwen-mt-uni",
    "qwen3.5-omni-plus-realtime",
    "qwen3.8-omni-flash",
    "qwen3.5-omni-plus",
    "qwen3.8-omni-flash-realtime",
];

const VISION_MODELS: &[&str] = &[
    "qwen-mt-image",
    "qwen-image-3.0",
    "happyhorse-1.0-video-edit",
    "happyhorse-1.1-r2v",
    "z-image-turbo",
    "video-style-transform",
    "happyhorse-1.1-t2v",
    "videoretalk",
    "qwen-image-3.0-pro",
    "qwen-mt-image-2.0",
    "happyhorse-1.1-i2v",
    "wanx-style-repaint-v1",
    "qwen-image-2.1-pro",
    "wanx-sketch-to-image-lite",
    "qwen-image-2.1-turbo",
    "wanx-poster-generation-v1",
    "wanx-virtualmodel",
    "wanx-x-painting",
];

const TTS_MODELS: &[&str] = &[
    // Sambert 系统音色（43）
    "sambert-zhide-v1",
    "sambert-zhida-v1",
    "sambert-zhishu-v1",
    "sambert-zhiyue-v1",
    "sambert-eva-v1",
    "sambert-beth-v1",
    "sambert-zhiye-v1",
    "sambert-zhiya-v1",
    "sambert-indah-v1",
    "sambert-cindy-v1",
    "sambert-zhiying-v1",
    "sambert-zhistella-v1",
    "sambert-perla-v1",
    "sambert-zhihao-v1",
    "sambert-zhilun-v1",
    "sambert-zhichu-v1",
    "sambert-zhimao-v1",
    "sambert-zhigui-v1",
    "sambert-zhinan-v1",
    "sambert-zhixiao-v1",
    "sambert-zhimo-v1",
    "sambert-zhiming-v1",
    "sambert-brian-v1",
    "sambert-betty-v1",
    "sambert-donna-v1",
    "sambert-zhiru-v1",
    "sambert-hanna-v1",
    "sambert-zhiqi-v1",
    "sambert-zhiting-v1",
    "sambert-zhiyuan-v1",
    "sambert-zhixiang-v1",
    "sambert-zhifei-v1",
    "sambert-zhijia-v1",
    "sambert-clara-v1",
    "sambert-waan-v1",
    "sambert-camila-v1",
    "sambert-zhiwei-v1",
    "sambert-zhijing-v1",
    "sambert-cally-v1",
    "sambert-zhimiao-emo-v1",
    "sambert-zhiqian-v1",
    "sambert-zhishuo-v1",
    "sambert-zhina-v1",
    // 其他 TTS / 声音复刻模型（8）
    "qwen3-tts-flash-realtime",
    "qwen-voice-enrollment",
    "qwen-audio-3.1-tts-plus",
    "qwen-audio-3.1-tts-next",
    "qwen3-tts-flash",
    "qwen-audio-3.1-tts-flash",
    "cosyvoice-v3.5-plus",
    "cosyvoice-v3.5-flash",
];

const ASR_MODELS: &[&str] = &[
    // Paraformer（4）
    "paraformer-v2",
    "paraformer-realtime-8k-v2",
    "paraformer-realtime-v2",
    "paraformer-8k-v2",
    // ASR / 实时语音（8）
    "qwen-audio-3.1-live",
    "fun-asr",
    "qwen3-asr-flash",
    "qwen3-asr-flash-realtime",
    "fun-asr-flash-8k-realtime",
    "fun-asr-realtime",
    "qwen3-asr-flash-filetrans",
    "fun-asr-flash-2026-06-15",
    // 语音识别 / 实时翻译 / 音频理解（9）
    "qwen-audio-3.1-realtime-flash",
    "qwen-audio-3.1-asr-flash-streaming",
    "qwen3.8-livetranslate-flash-realtime",
    "qwen-audio-3.1-asr-flash-filetrans",
    "qwen-audio-3.1-asr-flash-message",
    "qwen-audio-3.1-captioner",
    "qwen3-livetranslate-flash",
    "qwen-audio-3.1-asr-flash",
    "qwen-audio-3.1-realtime-plus",
];

const EMBEDDING_MODELS: &[&str] = &[
    "tongyi-embedding-vision-flash",
    "qwen3-vl-embedding",
    "qwen3.7-text-embedding-flash",
    "tongyi-embedding-vision-plus",
    "qwen3.7-text-embedding",
    "text-embedding-v4",
    "text-embedding-async-v2",
];

const RERANK_MODELS: &[&str] = &[
    "qwen3-rerank",
    "qwen3.7-text-rerank",
    "qwen3-vl-rerank",
];

pub fn build_bailian_presets(speech_only: bool) -> Vec<BailianModelPreset> {
    let mut out = Vec::new();
    if !speech_only {
        for name in CHAT_MODELS {
            out.push(BailianModelPreset {
                upstream_name: name,
                kind: "chat",
                dimensions: None,
            });
        }
        for name in VISION_MODELS {
            out.push(BailianModelPreset {
                upstream_name: name,
                kind: "vision",
                dimensions: None,
            });
        }
    }
    for name in TTS_MODELS {
        out.push(BailianModelPreset {
            upstream_name: name,
            kind: "tts",
            dimensions: None,
        });
    }
    for name in ASR_MODELS {
        out.push(BailianModelPreset {
            upstream_name: name,
            kind: "asr",
            dimensions: None,
        });
    }
    if !speech_only {
        for name in EMBEDDING_MODELS {
            out.push(BailianModelPreset {
                upstream_name: name,
                kind: "embedding",
                dimensions: Some(1024),
            });
        }
        for name in RERANK_MODELS {
            out.push(BailianModelPreset {
                upstream_name: name,
                kind: "rerank",
                dimensions: None,
            });
        }
    }
    out
}

pub fn bailian_api_root(base_url: Option<&str>) -> String {
    let raw = base_url
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("https://dashscope.aliyuncs.com");
    let trimmed = raw.trim_end_matches('/');
    if let Some(prefix) = trimmed.strip_suffix("/compatible-mode/v1") {
        prefix.trim_end_matches('/').to_string()
    } else if let Some(prefix) = trimmed.strip_suffix("/api/v1") {
        prefix.trim_end_matches('/').to_string()
    } else {
        trimmed.to_string()
    }
}

struct RemoteModelInfo {
    name: String,
    context_window: Option<u64>,
    max_input_tokens: Option<u64>,
    max_output_tokens: Option<u64>,
    prices_json: String,
}

struct RemoteLimitInfo {
    request_limit: Option<u64>,
    request_limit_period: Option<u64>,
    usage_limit: Option<u64>,
    usage_limit_field: Option<String>,
    usage_limit_period: Option<u64>,
    workspace_request_limit: Option<u64>,
    workspace_usage_limit: Option<u64>,
}

fn bailian_http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .pool_idle_timeout(Duration::from_secs(60))
            .pool_max_idle_per_host(8)
            .tcp_keepalive(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(8))
            .build()
            .expect("failed to initialize bailian reqwest client")
    })
}

async fn http_get_json(url: &str, api_key: &str) -> Result<JsonValue, (u16, &'static str, String)> {
    let resp = bailian_http_client()
        .get(url)
        .timeout(Duration::from_secs(20))
        .header("Authorization", format!("Bearer {}", api_key.trim()))
        .header("Content-Type", "application/json")
        .send()
        .await
        .map_err(|e| {
            (
                502,
                "BAILIAN_CATALOG_UNREACHABLE",
                format!("无法连接百炼模型管理接口: {}", e),
            )
        })?;

    let status = resp.status().as_u16();
    if status == 401 || status == 403 {
        return Err((
            502,
            "BAILIAN_CATALOG_UNAUTHORIZED",
            "百炼拒绝模型目录请求，请检查平台 API Key 与权限".to_string(),
        ));
    }
    if !(200..300).contains(&status) {
        return Err((
            502,
            "BAILIAN_CATALOG_ERROR",
            format!("百炼模型管理接口返回异常状态（HTTP {}）", status),
        ));
    }

    let body = resp.text().await.map_err(|e| {
        (
            502,
            "BAILIAN_CATALOG_UNREACHABLE",
            format!("读取百炼模型管理接口响应失败: {}", e),
        )
    })?;

    let parsed = parse_json(&body).map_err(|_| {
        (
            502,
            "BAILIAN_CATALOG_ERROR",
            "百炼模型管理接口返回了无效 JSON".to_string(),
        )
    })?;
    if parsed.get_bool("success") == Some(false) {
        let msg = parsed
            .get_str("message")
            .unwrap_or("百炼模型管理接口调用失败")
            .to_string();
        return Err((502, "BAILIAN_CATALOG_ERROR", msg));
    }
    Ok(parsed)
}

fn parse_prices_json(raw_prices: Option<&JsonValue>) -> String {
    let groups = match raw_prices.and_then(|v| v.as_array()) {
        Some(a) => a,
        None => return "[]".to_string(),
    };
    let mut entries = Vec::new();
    for group in groups {
        let range_name = group.get_str("range_name").unwrap_or("Default");
        let nested = match group.get("prices").and_then(|v| v.as_array()) {
            Some(a) => a,
            None => continue,
        };
        for item in nested {
            let p_type = item.get_str("type").unwrap_or("");
            let price = item
                .get_str("price")
                .map(|s| s.to_string())
                .or_else(|| item.get("price").and_then(|v| v.as_f64()).map(|n| n.to_string()))
                .unwrap_or_default();
            let price_unit = item.get_str("price_unit").unwrap_or("");
            let price_name = item.get_str("price_name").unwrap_or("");
            entries.push(format!(
                r#"{{"type":{},"price":{},"price_unit":{},"price_name":{},"range_name":{}}}"#,
                json_string(p_type),
                json_string(&price),
                json_string(price_unit),
                json_string(price_name),
                json_string(range_name),
            ));
        }
    }
    format!("[{}]", entries.join(","))
}

async fn fetch_remote_models(
    root: &str,
    api_key: &str,
) -> Result<BTreeMap<String, RemoteModelInfo>, (u16, &'static str, String)> {
    let mut out = BTreeMap::new();
    for page in 1..=10u32 {
        let url = format!(
            "{}/api/v1/models?page_no={}&page_size=100&language=zh-CN",
            root, page
        );
        let data = http_get_json(&url, api_key).await?;
        let output = match data.get("output") {
            Some(o) => o,
            None => break,
        };
        let rows = match output.get("models").and_then(|v| v.as_array()) {
            Some(a) if !a.is_empty() => a,
            _ => break,
        };
        for row in rows {
            let mid = match row.get_str("model").map(|s| s.trim()).filter(|s| !s.is_empty()) {
                Some(m) => m.to_string(),
                None => continue,
            };
            let name = row
                .get_str("name")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or(&mid)
                .to_string();
            let info = row.get("model_info");
            out.insert(
                mid,
                RemoteModelInfo {
                    name,
                    context_window: info.and_then(|i| i.get_u64("context_window")),
                    max_input_tokens: info.and_then(|i| i.get_u64("max_input_tokens")),
                    max_output_tokens: info.and_then(|i| i.get_u64("max_output_tokens")),
                    prices_json: parse_prices_json(row.get("prices")),
                },
            );
        }
        let total = output.get_u64("total").unwrap_or(out.len() as u64) as usize;
        if out.len() >= total {
            break;
        }
    }
    Ok(out)
}

async fn fetch_remote_limits(
    root: &str,
    api_key: &str,
) -> Result<BTreeMap<String, RemoteLimitInfo>, (u16, &'static str, String)> {
    let mut out = BTreeMap::new();
    for page in 1..=10u32 {
        let url = format!(
            "{}/api/v1/models/limits?page_no={}&page_size=100",
            root, page
        );
        let data = http_get_json(&url, api_key).await?;
        let output = match data.get("output") {
            Some(o) => o,
            None => break,
        };
        let rows = match output.get("quotas").and_then(|v| v.as_array()) {
            Some(a) if !a.is_empty() => a,
            _ => break,
        };
        for row in rows {
            let mid = match row.get_str("model").map(|s| s.trim()).filter(|s| !s.is_empty()) {
                Some(m) => m.to_string(),
                None => continue,
            };
            let ml = row.get("model_limit");
            let wl = row.get("workspace_limit");
            out.insert(
                mid,
                RemoteLimitInfo {
                    request_limit: ml.and_then(|m| m.get_u64("request_limit")),
                    request_limit_period: ml.and_then(|m| m.get_u64("request_limit_period")),
                    usage_limit: ml.and_then(|m| m.get_u64("usage_limit")),
                    usage_limit_field: ml
                        .and_then(|m| m.get_str("usage_limit_field"))
                        .map(|s| s.to_string()),
                    usage_limit_period: ml.and_then(|m| m.get_u64("usage_limit_period")),
                    workspace_request_limit: wl.and_then(|w| w.get_u64("request_limit")),
                    workspace_usage_limit: wl.and_then(|w| w.get_u64("usage_limit")),
                },
            );
        }
        let total = output.get_u64("total").unwrap_or(out.len() as u64) as usize;
        if out.len() >= total {
            break;
        }
    }
    Ok(out)
}

impl GatewayApp {
    /// `POST /api/models/platforms/import-bailian` and `POST /api/models/platforms/import-bailian-speech`
    pub(crate) async fn handle_import_bailian(
        &self,
        req: &HttpRequest,
        speech_only: bool,
    ) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let platform_id = json.get_str("id").unwrap_or("").trim();
        if platform_id.is_empty() {
            return HttpResponse::error(400, "INVALID_PLATFORM", "平台 ID 不能为空");
        }

        let platforms = match self.model_catalog.list_platforms(&principal.user_id).await {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let platform = match platforms.into_iter().find(|p| p.id == platform_id) {
            Some(p) => p,
            None => return HttpResponse::error(404, "PLATFORM_NOT_FOUND", "平台不存在"),
        };
        if !platform.provider.eq_ignore_ascii_case("dashscope") {
            return HttpResponse::error(422, "INVALID_MODEL_PROVIDER", "请选择 DashScope 平台");
        }

        let existing = match self.model_catalog.list_models(&principal.user_id, true).await {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let mut existing_lower: BTreeSet<String> = existing
            .iter()
            .filter(|m| m.platform_id == platform.id)
            .map(|m| m.upstream_name.to_ascii_lowercase())
            .collect();

        let presets = build_bailian_presets(speech_only);
        let mut added_models: usize = 0;
        for preset in presets {
            let key = preset.upstream_name.to_ascii_lowercase();
            if existing_lower.contains(&key) {
                continue;
            }
            match self
                .model_catalog
                .create_model(
                    &principal.user_id,
                    preset.upstream_name,
                    preset.upstream_name,
                    &platform.id,
                    preset.kind,
                    true,
                    None,
                    None,
                    false,
                    preset.dimensions,
                )
                .await
            {
                Ok(_) => {
                    existing_lower.insert(key);
                    added_models += 1;
                }
                Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
            }
        }

        HttpResponse::json(
            200,
            format!(r#"{{"ok":true,"added_models":{}}}"#, added_models),
        )
    }

    /// `POST /api/models/platforms/quotas`
    pub(crate) async fn handle_bailian_quotas(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let platform_id = json.get_str("id").unwrap_or("").trim();
        if platform_id.is_empty() {
            return HttpResponse::error(400, "INVALID_PLATFORM", "平台 ID 不能为空");
        }

        let platforms = match self.model_catalog.list_platforms(&principal.user_id).await {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let platform = match platforms.into_iter().find(|p| p.id == platform_id) {
            Some(p) => p,
            None => return HttpResponse::error(404, "PLATFORM_NOT_FOUND", "平台不存在"),
        };
        if !platform.provider.eq_ignore_ascii_case("dashscope") {
            return HttpResponse::error(
                422,
                "INVALID_MODEL_PROVIDER",
                "仅 DashScope 平台支持查询限流与定价信息",
            );
        }

        let api_key = match self.model_catalog.decrypt_platform_key(&platform) {
            Ok(Some(k)) if !k.trim().is_empty() => k,
            Ok(_) => {
                return HttpResponse::error(
                    422,
                    "MODEL_KEY_REQUIRED",
                    "请先为该百炼平台配置 API Key",
                );
            }
            Err(e) => return HttpResponse::error(500, "DECRYPT_ERROR", &e),
        };

        let root = bailian_api_root(platform.base_url.as_deref());
        if let Err(e) = validate_outbound_url(&root, false) {
            return HttpResponse::error(400, "INVALID_BASE_URL", &e);
        }

        let remote_models = match fetch_remote_models(&root, &api_key).await {
            Ok(m) => m,
            Err((status, code, msg)) => return HttpResponse::error(status, code, &msg),
        };
        let remote_limits = match fetch_remote_limits(&root, &api_key).await {
            Ok(l) => l,
            Err((status, code, msg)) => return HttpResponse::error(status, code, &msg),
        };

        let saved_names: BTreeSet<String> = self
            .model_catalog
            .list_models(&principal.user_id, true)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|m| m.platform_id == platform.id)
            .map(|m| m.upstream_name)
            .collect();

        let target_ids: Vec<String> = if saved_names.is_empty() {
            remote_models.keys().cloned().collect()
        } else {
            saved_names.into_iter().collect()
        };

        let mut items = Vec::new();
        for model_id in target_ids {
            let rm = remote_models.get(&model_id);
            let lim = remote_limits.get(&model_id);
            if rm.is_none() && lim.is_none() {
                continue;
            }
            let display = rm.map(|r| r.name.as_str()).unwrap_or(&model_id);
            let prices_json = rm.map(|r| r.prices_json.as_str()).unwrap_or("[]");
            items.push(format!(
                r#"{{"model":{},"name":{},"context_window":{},"max_input_tokens":{},"max_output_tokens":{},"request_limit":{},"request_limit_period":{},"usage_limit":{},"usage_limit_field":{},"usage_limit_period":{},"workspace_request_limit":{},"workspace_usage_limit":{},"prices":{}}}"#,
                json_string(&model_id),
                json_string(display),
                json_opt_u64(rm.and_then(|r| r.context_window)),
                json_opt_u64(rm.and_then(|r| r.max_input_tokens)),
                json_opt_u64(rm.and_then(|r| r.max_output_tokens)),
                json_opt_u64(lim.and_then(|l| l.request_limit)),
                json_opt_u64(lim.and_then(|l| l.request_limit_period)),
                json_opt_u64(lim.and_then(|l| l.usage_limit)),
                json_opt_string(lim.and_then(|l| l.usage_limit_field.as_deref())),
                json_opt_u64(lim.and_then(|l| l.usage_limit_period)),
                json_opt_u64(lim.and_then(|l| l.workspace_request_limit)),
                json_opt_u64(lim.and_then(|l| l.workspace_usage_limit)),
                prices_json,
            ));
        }

        HttpResponse::json(
            200,
            format!(
                r#"{{"ok":true,"platform_id":{},"models":[{}]}}"#,
                json_string(&platform.id),
                items.join(","),
            ),
        )
    }

    /// `POST /api/models/clear-local-voice-profiles`
    pub(crate) async fn handle_clear_local_voice_profiles(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let model_id = json.get_str("id").unwrap_or("").trim();
        if model_id.is_empty() {
            return HttpResponse::error(400, "INVALID_MODEL", "模型 ID 不能为空");
        }

        let removed: usize = if let Some(ref pg) = self.pg {
            let uid: i64 = match principal.user_id.trim().parse() {
                Ok(v) => v,
                Err(_) => {
                    return HttpResponse::error(400, "INVALID_USER_ID", "invalid numeric user id")
                }
            };
            let sql = "DELETE FROM identity.voice_profiles WHERE user_id = $1 AND model_id = $2 RETURNING id::text AS id";
            match pg.query_params(sql, &[&uid, &model_id]).await {
                Ok(rows) => rows.len(),
                Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
            }
        } else {
            0
        };

        HttpResponse::json(
            200,
            format!(r#"{{"ok":true,"removed_voice_profiles":{}}}"#, removed),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bailian_presets_counts_and_api_root_match_catalog() {
        let all = build_bailian_presets(false);
        let speech = build_bailian_presets(true);
        assert_eq!(all.len(), 131);
        assert_eq!(speech.len(), 72);
        assert_eq!(
            bailian_api_root(Some("https://dashscope.aliyuncs.com/compatible-mode/v1/")),
            "https://dashscope.aliyuncs.com"
        );
        assert_eq!(
            bailian_api_root(Some("https://dashscope.aliyuncs.com/api/v1")),
            "https://dashscope.aliyuncs.com"
        );
        assert_eq!(bailian_api_root(None), "https://dashscope.aliyuncs.com");
    }
}
