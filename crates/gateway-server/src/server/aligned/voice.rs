//! Voice preview, compatibility endpoints, ASR model health, and profile deletion handlers.

use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_string, parse_json};
use crate::modules::voice_pg;

use super::parse_pg_uid;

impl GatewayApp {
    pub(crate) async fn handle_voice_preview(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let endpoint = self
            .config
            .cosyvoice_endpoint
            .as_deref()
            .filter(|s| !s.trim().is_empty());
        let base = match endpoint {
            Some(b) => b,
            None => {
                return HttpResponse::error(
                    503,
                    "SPEECH_MODEL_UNAVAILABLE",
                    "本地语音合成服务未配置，无法生成音色试听",
                );
            }
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let raw_voice = json
            .get_str("system_model_id")
            .or_else(|| json.get_str("voice_id"))
            .or_else(|| json.get_str("voice"))
            .unwrap_or("")
            .trim();
        if raw_voice.is_empty() {
            return HttpResponse::error(400, "VOICE_NOT_FOUND", "必须指定试听音色");
        }
        let resolved_voice = self
            .resolve_user_voice_target(&principal.user_id, raw_voice)
            .await;
        let raw_voice = resolved_voice.as_str();
        let (tts_voice, default_text, content_type) =
            if let Some(spk) = raw_voice.strip_prefix("local:cosyvoice2:") {
                let text = match spk {
                    "my_voice_calm" => {
                        "你好，这是一段舒缓自然的音色试听，希望能带来更轻松的对话体验。"
                    }
                    "my_voice_bright" => {
                        "你好，这是一段明亮清晰的音色试听，节奏轻快有活力，随时准备开始对话。"
                    }
                    _ => "你好，我是你的专属语音助手，现在已经切换到 CosyVoice2 实时流式合成。",
                };
                (spk, text, "audio/wav")
            } else if let Some(edge_name) = raw_voice.strip_prefix("local:edge-tts:") {
                let text = match edge_name {
                    "zh-HK-HiuMaanNeural" => "你好，我系晓曼，你可以直接同我倾计。",
                    "zh-CN-YunxiNeural" => "你好，我是云希，你可以直接跟我说话。",
                    "zh-CN-XiaoxiaoNeural" => "你好，我是晓晓，你可以直接跟我说话。",
                    _ => {
                        return HttpResponse::error(
                            404,
                            "VOICE_NOT_FOUND",
                            "不支持的系统 Edge 音色",
                        );
                    }
                };
                (edge_name, text, "audio/mpeg")
            } else {
                return HttpResponse::error(404, "VOICE_NOT_FOUND", "不支持的音色标识");
            };
        let text = json
            .get_str("text")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(default_text);
        let speed = match Self::parse_voice_speed(&json) {
            Ok(s) => s,
            Err(resp) => return resp,
        };
        let tts_format = if raw_voice.starts_with("local:edge-tts:") {
            "mp3"
        } else {
            "wav"
        };
        let payload = format!(
            r#"{{"text":{},"voice":{},"format":{},"speed":{:.2}}}"#,
            json_string(text),
            json_string(tts_voice),
            json_string(tts_format),
            speed,
        );
        let url = format!("{}/tts", base.trim_end_matches('/'));
        let bearer = format!("Bearer {}", self.config.app_secret_key);
        let resp = crate::infra::internal_http::post_bytes(
            &url,
            &[
                ("Content-Type", "application/json"),
                ("Authorization", &bearer),
            ],
            payload.as_bytes(),
            std::time::Duration::from_secs(90),
        ).await;
        match resp {
            Ok(r) if r.is_success() && !r.body.is_empty() => {
                HttpResponse::bytes(200, content_type, r.body)
            }
            Ok(r) if r.status == 404 => {
                let snippet: String = r.text_lossy().chars().take(200).collect();
                eprintln!(
                    "[gateway] voice_preview upstream_not_found voice={} url={} status=404 body={:?}",
                    raw_voice, url, snippet
                );
                HttpResponse::error(404, "VOICE_NOT_FOUND", "音色不存在或未在本地语音服务中注册")
            }
            Ok(r) if r.status == 401 || r.status == 403 => {
                let snippet: String = r.text_lossy().chars().take(200).collect();
                eprintln!(
                    "[gateway] voice_preview upstream_auth_error voice={} url={} status={} body={:?}",
                    raw_voice, url, r.status, snippet
                );
                HttpResponse::error(502, "UPSTREAM_TTS_AUTH_ERROR", "本地语音合成服务鉴权失败")
            }
            Ok(r) if (400..500).contains(&r.status) => {
                let snippet: String = r.text_lossy().chars().take(200).collect();
                eprintln!(
                    "[gateway] voice_preview upstream_client_error voice={} url={} status={} body={:?}",
                    raw_voice, url, r.status, snippet
                );
                HttpResponse::error(400, "VOICE_PREVIEW_INVALID", "语音试听请求参数无效")
            }
            Ok(r) => {
                let snippet: String = r.text_lossy().chars().take(200).collect();
                eprintln!(
                    "[gateway] voice_preview upstream_server_error voice={} url={} status={} body_len={} body={:?}",
                    raw_voice,
                    url,
                    r.status,
                    r.body.len(),
                    snippet
                );
                HttpResponse::error(
                    502,
                    "SPEECH_MODEL_UNAVAILABLE",
                    "本地语音合成服务异常，请检查 CosyVoice 服务日志",
                )
            }
            Err(err) => {
                eprintln!(
                    "[gateway] voice_preview transport_error voice={} url={} err={}",
                    raw_voice, url, err
                );
                HttpResponse::error(
                    503,
                    "SPEECH_MODEL_UNAVAILABLE",
                    "语音试听合成服务暂不可用，请检查本地 CosyVoice 服务状态",
                )
            }
        }
    }

    pub(crate) async fn handle_voice_compat_endpoint(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.authenticate(req).await {
            return resp;
        }
        HttpResponse::error(
            501,
            "SPEECH_MODEL_UNAVAILABLE",
            "该语音接口已退役，请使用 LiveKit WebRTC 实时语音通话与服务端 VAD 打断",
        )
    }

    pub(crate) async fn handle_voice_asr_model(&self, req: &HttpRequest) -> HttpResponse {
        if let Err(resp) = self.authenticate(req).await {
            return resp;
        }
        let path = req.path.split('?').next().unwrap_or(&req.path);
        if path == "/api/voice/asr-model/info" {
            let health_url = format!(
                "{}/health",
                self.config.voice.voice_media_http_url.trim_end_matches('/')
            );
            match crate::infra::internal_http::get_bytes(
                &health_url,
                &[],
                std::time::Duration::from_secs(3),
            ).await {
                Ok(r) if r.is_success() => match parse_json(&r.text_lossy()) {
                    Ok(health_json) => {
                        let sensevoice_ready =
                            health_json.get_bool("sensevoice_ready").unwrap_or(false);
                        let streaming_asr_ready =
                            health_json.get_bool("streaming_asr_ready").unwrap_or(false);
                        return HttpResponse::json(
                            200,
                            format!(
                                r#"{{"status":"ok","voice_media_reachable":true,"sensevoice_ready":{},"streaming_asr_ready":{},"zipformer_ready":{}}}"#,
                                sensevoice_ready, streaming_asr_ready, streaming_asr_ready
                            ),
                        );
                    }
                    Err(e) => {
                        eprintln!(
                            "[gateway] asr_model_info invalid_json url={} err={}",
                            health_url, e
                        );
                        return HttpResponse::json(
                            502,
                            format!(
                                r#"{{"status":"invalid_response","voice_media_reachable":false,"sensevoice_ready":false,"streaming_asr_ready":false,"zipformer_ready":false,"error":{}}}"#,
                                json_string(&format!("invalid voice-media /health JSON: {}", e))
                            ),
                        );
                    }
                },
                Ok(r) => {
                    eprintln!(
                        "[gateway] asr_model_info upstream_error url={} status={}",
                        health_url, r.status
                    );
                    return HttpResponse::json(
                        502,
                        format!(
                            r#"{{"status":"upstream_error","voice_media_reachable":false,"sensevoice_ready":false,"streaming_asr_ready":false,"zipformer_ready":false,"error":{}}}"#,
                            json_string(&format!("voice-media /health returned HTTP {}", r.status))
                        ),
                    );
                }
                Err(err) => {
                    eprintln!(
                        "[gateway] asr_model_info transport_error url={} err={}",
                        health_url, err
                    );
                    return HttpResponse::json(
                        503,
                        format!(
                            r#"{{"status":"unavailable","voice_media_reachable":false,"sensevoice_ready":false,"streaming_asr_ready":false,"zipformer_ready":false,"error":{}}}"#,
                            json_string(&err)
                        ),
                    );
                }
            }
        }
        HttpResponse::error(
            503,
            "ASR_MODEL_NOT_PACKAGED",
            "离线 ASR 模型压缩包尚未在当前 Rust 网关提供直链下载，请使用服务端流式识别模式",
        )
    }

    // ========================================================================
    // 08-Voice Alignment: Delete Profile & WebRTC Session Alias
    // ========================================================================

    pub(crate) async fn handle_voice_delete(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let voice_id = json
            .get_str("voice_id")
            .or_else(|| json.get_str("id"))
            .unwrap_or("")
            .trim();
        if voice_id.is_empty() {
            return HttpResponse::error(400, "INVALID_VOICE_ID", "voice_id is required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(404, "NOT_FOUND", "voice profile not found"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let target_profile = voice_pg::list_voice_profiles(pg, uid)
            .await
            .ok()
            .and_then(|list| list.into_iter().find(|p| p.id == voice_id));
        match voice_pg::delete_voice_profile(pg, uid, voice_id).await {
            Ok(true) => {
                if let Some(prof) = target_profile {
                    if let Some(ref tts_base) = self
                        .config
                        .cosyvoice_endpoint
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                    {
                        let unreg_url =
                            format!("{}/speakers/unregister", tts_base.trim_end_matches('/'));
                        let bearer = format!("Bearer {}", self.config.app_secret_key);
                        let body = format!(
                            r#"{{"speaker_id":{}}}"#,
                            json_string(&prof.upstream_voice_id)
                        );
                        let _ = crate::infra::internal_http::post_bytes(
                            &unreg_url,
                            &[
                                ("Content-Type", "application/json"),
                                ("Authorization", &bearer),
                            ],
                            body.as_bytes(),
                            std::time::Duration::from_secs(10),
                        )
                        .await;
                    }
                    if let (Some(ref minio), Some(ref uri)) =
                        (self.minio_s3.as_ref(), prof.ref_audio_uri.as_deref())
                    {
                        let prefix = format!("minio://{}/", self.config.minio_voice_bucket);
                        if let Some(key) = uri.strip_prefix(&prefix) {
                            let _ = minio.delete_object(&self.config.minio_voice_bucket, key).await;
                        }
                    }
                }
                self.redis_cache.invalidate("cache:cosyvoice:speakers").await;
                HttpResponse::json(200, r#"{"ok":true,"deleted":true}"#.to_string())
            }
            Ok(false) => HttpResponse::error(404, "NOT_FOUND", "voice profile not found"),
            Err(e) => HttpResponse::error(400, "VOICE_DELETE_FAILED", &e),
        }
    }
}


