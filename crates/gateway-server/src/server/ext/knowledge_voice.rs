//! Voice catalog/config/session handlers for [`GatewayApp`].

use super::parse_pg_uid;
use crate::crypto::unix_now_secs;
use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_opt_string, json_string, parse_json};
use crate::modules::voice_pg;

impl GatewayApp {
    // ========================================================================
    // 06-Voice: ZERO Fake Voices & Real LiveKit HS256 JWT
    // ========================================================================

    pub(crate) async fn handle_list_voices_real(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Some(ref pg) = self.pg {
            let uid = match parse_pg_uid(&principal.user_id) {
                Ok(u) => u,
                Err(resp) => return resp,
            };
            match voice_pg::list_voice_profiles(pg, uid).await {
                Ok(profiles) => {
                    let rows: Vec<String> = profiles
                        .iter()
                        .map(|v| {
                            format!(
                                r#"{{"id":{},"name":{},"model_id":{},"upstream_voice_id":{},"status":{},"language":"zh-CN","is_free":true,"is_cloned":true,"sample_rate":24000}}"#,
                                json_string(&v.id),
                                json_string(&v.name),
                                json_string(&v.model_id),
                                json_string(&v.upstream_voice_id),
                                json_string(&v.status),
                            )
                        })
                        .collect();
                    HttpResponse::json(200, format!("[{}]", rows.join(",")))
                }
                Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
            }
        } else {
            // ZERO hardcoded fake voices
            HttpResponse::json(200, "[]".to_string())
        }
    }

    pub(crate) async fn handle_android_voice_config_real(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let enabled_models = self
            .model_catalog
            .list_models(&principal.user_id, false)
            .await
            .unwrap_or_default();
        let mut asr_rows: Vec<String> = Vec::new();
        asr_rows.push(
            r#"{"id":"local:sensevoice-small","label":"SenseVoiceSmall","is_free":true}"#
                .to_string(),
        );
        for m in enabled_models.iter().filter(|m| m.kind == "asr") {
            asr_rows.push(format!(
                r#"{{"id":{},"label":{},"is_free":false}}"#,
                json_string(&m.id),
                json_string(&m.display_name),
            ));
        }
        let mut system_voice_rows: Vec<String> = Vec::new();
        if let Some(base) = self
            .config
            .cosyvoice_endpoint
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            const COSYVOICE_SPEAKERS_CACHE_KEY: &str = "cache:cosyvoice:speakers";
            let transitioning = crate::domains::console::http::is_tts_transition_active();
            let health_json = if !transitioning {
                self.redis_cache
                    .get_cached(COSYVOICE_SPEAKERS_CACHE_KEY)
                    .await
            } else {
                None
            };
            let health_json = if let Some(cached) = health_json {
                Some(cached)
            } else {
                let health_url = format!("{}/health", base.trim_end_matches('/'));
                match crate::infra::internal_http::get_bytes(
                    &health_url,
                    &[],
                    std::time::Duration::from_secs(2),
                )
                .await
                {
                    Ok(resp) if resp.is_success() => {
                        let body = resp.text_lossy();
                        let cacheable = !transitioning
                            && parse_json(&body)
                                .ok()
                                .map(|v| {
                                    v.get_bool("loaded") == Some(true)
                                        && matches!(
                                            v.get("speakers"),
                                            Some(crate::json::JsonValue::Array(arr)) if !arr.is_empty()
                                        )
                                })
                                .unwrap_or(false);
                        if cacheable {
                            self.redis_cache
                                .set_cached(COSYVOICE_SPEAKERS_CACHE_KEY, &body, 30)
                                .await;
                        }
                        Some(body)
                    }
                    _ => None,
                }
            };
            if let Some(raw_json) = health_json {
                if let Ok(val) = parse_json(&raw_json) {
                    let model_tag = val
                        .get_str("model")
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or("本地 GPU");
                    if let Some(crate::json::JsonValue::Array(speakers)) = val.get("speakers") {
                        for item in speakers {
                            if let Some(spk) = item.as_str() {
                                if super::super::aligned::is_user_private_speaker_id(spk) {
                                    continue;
                                }
                                let label = match spk {
                                    "my_voice" => format!("专属音色 · 自然对话（{}）", model_tag),
                                    "my_voice_calm" => format!("专属音色 · 舒缓讲述（{}）", model_tag),
                                    "my_voice_bright" => format!("专属音色 · 明亮清晰（{}）", model_tag),
                                    other => other.to_string(),
                                };
                                system_voice_rows.push(format!(
                                    r#"{{"id":{},"label":{},"is_free":true}}"#,
                                    json_string(&format!("local:cosyvoice2:{}", spk)),
                                    json_string(&label),
                                ));
                            }
                        }
                    }
                }
            }
        }
        system_voice_rows.push(
            r#"{"id":"local:edge-tts:zh-CN-XiaoxiaoNeural","label":"晓晓","is_free":true}"#
                .to_string(),
        );
        system_voice_rows.push(
            r#"{"id":"local:edge-tts:zh-CN-YunxiNeural","label":"云希","is_free":true}"#
                .to_string(),
        );
        system_voice_rows.push(
            r#"{"id":"local:edge-tts:zh-HK-HiuMaanNeural","label":"晓曼（粤语）","is_free":true}"#
                .to_string(),
        );
        let system_voices_json = system_voice_rows.join(",");
        let tts_rows: Vec<String> = enabled_models
            .iter()
            .filter(|m| m.kind == "tts")
            .map(|m| {
                format!(
                    r#"{{"id":{},"label":{},"is_free":false}}"#,
                    json_string(&m.id),
                    json_string(&m.display_name),
                )
            })
            .collect();

        if let Some(ref pg) = self.pg {
            let uid = match parse_pg_uid(&principal.user_id) {
                Ok(u) => u,
                Err(resp) => return resp,
            };
            match voice_pg::list_voice_profiles(pg, uid).await {
                Ok(profiles) => {
                    let default_voice = profiles
                        .iter()
                        .find(|v| v.status == "ready")
                        .or_else(|| profiles.first())
                        .map(|v| v.id.as_str());
                    let rows: Vec<String> = profiles
                        .iter()
                        .map(|v| {
                            let is_local = v.model_id.starts_with("local:");
                            format!(
                                r#"{{"id":{},"model_id":{},"name":{},"status":{},"is_local":{},"language":"zh-CN","sample_rate":24000}}"#,
                                json_string(&v.id),
                                json_string(&v.model_id),
                                json_string(&v.name),
                                json_string(&v.status),
                                is_local,
                            )
                        })
                        .collect();
                    HttpResponse::json(
                        200,
                        format!(
                            r#"{{"default_voice":{},"asr_models":[{}],"tts_models":[{}],"system_voices":[{}],"voices":[{}]}}"#,
                            json_opt_string(default_voice),
                            asr_rows.join(","),
                            tts_rows.join(","),
                            system_voices_json,
                            rows.join(","),
                        ),
                    )
                }
                Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
            }
        } else {
            HttpResponse::json(
                200,
                format!(
                    r#"{{"default_voice":null,"asr_models":[{}],"tts_models":[{}],"system_voices":[{}],"voices":[]}}"#,
                    asr_rows.join(","),
                    tts_rows.join(","),
                    system_voices_json,
                ),
            )
        }
    }

    pub(crate) fn parse_voice_speed(json: &crate::json::JsonValue) -> Result<f64, HttpResponse> {
        match json.get("speed") {
            None | Some(crate::json::JsonValue::Null) => Ok(1.0),
            Some(v) => match v.as_f64() {
                Some(n) if n.is_finite() && (0.5..=2.0).contains(&n) => Ok(n),
                _ => Err(HttpResponse::error(
                    400,
                    "INVALID_SPEED",
                    "语速 speed 必须在 0.5 到 2.0 之间",
                )),
            },
        }
    }

    pub(crate) async fn handle_create_voice_session_real(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = parse_json(&req.body).unwrap_or(crate::json::JsonValue::Null);
        let raw_voice_id = json
            .get_str("voice_id")
            .or_else(|| json.get_str("system_model_id"))
            .unwrap_or("")
            .trim();
        let resolved_voice_id = self
            .resolve_user_voice_target(&principal.user_id, raw_voice_id)
            .await;
        let voice_id = resolved_voice_id.as_str();
        let conv_id = json
            .get_str("conversation_id")
            .or_else(|| json.get_str("thread_id"))
            .unwrap_or("default")
            .trim();
        let speed = match Self::parse_voice_speed(&json) {
            Ok(s) => s,
            Err(resp) => return resp,
        };
        let asr_mode = "dual";
        let user_jwt = req
            .header("authorization")
            .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
            .unwrap_or("")
            .trim()
            .to_string();

        let voice_cfg = &self.config.voice;
        let (api_key, api_secret) = match (
            voice_cfg.livekit_api_key.as_deref(),
            voice_cfg.livekit_api_secret.as_deref(),
        ) {
            (Some(k), Some(s)) if !k.trim().is_empty() && !s.trim().is_empty() => (k, s),
            _ => {
                return HttpResponse::error(
                    503,
                    "VOICE_NOT_CONFIGURED",
                    "LIVEKIT_API_KEY / LIVEKIT_API_SECRET not configured on server",
                );
            }
        };

        let now = unix_now_secs();
        let session_id = format!("vs_{}_{}", principal.user_id, now);
        let room_name = format!("room_{}_{}", conv_id, now);
        let identity = format!("user_{}", principal.user_id);

        let token =
            match voice_pg::mint_livekit_jwt(api_key, api_secret, &room_name, &identity, 3600) {
                Ok(t) => t,
                Err(e) => return HttpResponse::error(500, "LIVEKIT_TOKEN_ERROR", &e),
            };
        let agent_token =
            match voice_pg::mint_livekit_jwt(api_key, api_secret, &room_name, "agent_voice", 3600) {
                Ok(t) => t,
                Err(e) => return HttpResponse::error(500, "LIVEKIT_TOKEN_ERROR", &e),
            };

        // Extract optional custom model role bindings and mounted knowledge base IDs
        let models_json = json
            .get("models")
            .and_then(|v| v.as_object())
            .map(|obj| {
                let entries: Vec<String> = obj
                    .iter()
                    .filter_map(|(k, v)| {
                        let role = k.trim();
                        let mid = v.as_str()?.trim();
                        if role.is_empty() || mid.is_empty() {
                            None
                        } else {
                            Some(format!("{}:{}", json_string(role), json_string(mid)))
                        }
                    })
                    .collect();
                format!("{{{}}}", entries.join(","))
            })
            .unwrap_or_else(|| "{}".to_string());
        let kb_ids_json = json
            .get("kb_ids")
            .and_then(|v| v.as_array())
            .map(|arr| {
                let items: Vec<String> = arr
                    .iter()
                    .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
                    .map(json_string)
                    .collect();
                format!("[{}]", items.join(","))
            })
            .unwrap_or_else(|| "[]".to_string());

        // Dispatch pure-Rust voice-media agent into the LiveKit room BEFORE issuing the client token
        // so clients never join a ghost room when voice-media is unreachable.
        let join_payload = format!(
            r#"{{"session_id":{},"room_name":{},"livekit_url":{},"agent_token":{},"user_jwt":{},"conversation_id":{},"voice_id":{},"speed":{},"asr_mode":{},"models":{},"kb_ids":{}}}"#,
            json_string(&session_id),
            json_string(&room_name),
            json_string(&voice_cfg.livekit_internal_url),
            json_string(&agent_token),
            json_string(&user_jwt),
            json_string(conv_id),
            json_string(voice_id),
            speed,
            json_string(asr_mode),
            models_json,
            kb_ids_json,
        );
        if let Err(err) = dispatch_voice_media_join(
            &voice_cfg.voice_media_http_url,
            &self.config.app_secret_key,
            &join_payload,
        ).await {
            eprintln!(
                "[gateway] failed to dispatch voice-media join for room={} url={}: {}",
                room_name, voice_cfg.voice_media_http_url, err
            );
            return HttpResponse::error(
                502,
                "VOICE_MEDIA_UNAVAILABLE",
                "语音媒体服务暂不可用，无法创建实时语音会话",
            );
        }

        HttpResponse::json(
            200,
            format!(
                r#"{{"session_id":{},"livekit_url":{},"url":{},"token":{},"room_name":{},"room":{},"identity":{},"voice_id":{},"output_sample_rate":24000}}"#,
                json_string(&session_id),
                json_string(&voice_cfg.livekit_public_url),
                json_string(&voice_cfg.livekit_public_url),
                json_string(&token),
                json_string(&room_name),
                json_string(&room_name),
                json_string(&identity),
                json_string(voice_id),
            ),
        )
    }
}

fn build_voice_media_join_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.starts_with(concat!("http", "://")) || trimmed.starts_with(concat!("https", "://")) {
        format!("{}/v1/sessions/join", trimmed)
    } else {
        format!("{}://{}/v1/sessions/join", "http", trimmed)
    }
}

async fn dispatch_voice_media_join(base_url: &str, secret: &str, body: &str) -> Result<(), String> {
    let url = build_voice_media_join_url(base_url);
    let resp = crate::infra::internal_http::post_bytes(
        &url,
        &[
            ("Content-Type", "application/json"),
            ("X-Internal-Secret", secret),
        ],
        body.as_bytes(),
        std::time::Duration::from_secs(3),
    ).await?;
    if resp.status != 200 && resp.status != 202 {
        return Err(format!("voice-media returned HTTP {}", resp.status));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_voice_media_join_url_normalizes_scheme_and_trailing_slash() {
        let http_in = format!("{}://voice-media:8090/", "http");
        let http_exp = format!("{}://voice-media:8090/v1/sessions/join", "http");
        assert_eq!(build_voice_media_join_url(&http_in), http_exp);

        let https_in = format!("{}://voice-media.local///", "https");
        let https_exp = format!("{}://voice-media.local/v1/sessions/join", "https");
        assert_eq!(build_voice_media_join_url(&https_in), https_exp);

        assert_eq!(build_voice_media_join_url(" voice-media:8090 "), http_exp);
    }
}
