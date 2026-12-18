//! Voice clone enrollment (`POST /api/voice/enroll`), ffmpeg normalization (24kHz mono 16-bit WAV),
//! optional SenseVoice transcription, MinIO archival, and dynamic TTS gateway hot-registration.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::crypto::unix_now_secs;
use crate::domains::knowledge::http::{extract_multipart_boundary, parse_multipart_form_data};
use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_string, parse_json};
use crate::modules::voice_pg;

use super::parse_pg_uid;

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

const MAX_ENROLL_AUDIO_BYTES: usize = 12 * 1024 * 1024;
const MIN_REF_AUDIO_SECS: f64 = 3.0;
const MAX_REF_AUDIO_SECS: f64 = 30.0;
const COSYVOICE_SPEAKERS_CACHE_KEY: &str = "cache:cosyvoice:speakers";
static ENROLL_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn next_enroll_tmp_stem(ts_nanos: u128, seq: u64) -> String {
    format!("enroll_{ts_nanos}_{seq}")
}

fn validate_ref_audio_duration(duration: f64) -> Result<(), String> {
    if !duration.is_finite() || duration < MIN_REF_AUDIO_SECS {
        return Err(format!(
            "参考音频过短（当前 {:.1} 秒），请上传至少 3 秒的清晰人声录音",
            duration.max(0.0)
        ));
    }
    if duration > MAX_REF_AUDIO_SECS {
        return Err(format!(
            "参考音频过长（当前 {:.1} 秒），请裁剪至 30 秒以内（建议 5~15 秒）",
            duration
        ));
    }
    Ok(())
}

fn build_register_speaker_payload(
    speaker_id: &str,
    ref_text: &str,
    language: &str,
    wav_24k: &[u8],
) -> String {
    format!(
        r#"{{"speaker_id":{},"ref_text":{},"language":{},"ref_audio_base64":{}}}"#,
        json_string(speaker_id),
        json_string(ref_text),
        json_string(language),
        json_string(&base64_encode(wav_24k)),
    )
}

fn build_unregister_speaker_payload(speaker_id: &str) -> String {
    format!(r#"{{"speaker_id":{}}}"#, json_string(speaker_id))
}

pub(crate) fn is_user_private_speaker_id(spk: &str) -> bool {
    let Some(rest) = spk.strip_prefix('u') else {
        return false;
    };
    let Some((digits, tail)) = rest.split_once('_') else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) && !tail.is_empty()
}

fn sanitize_audio_ext(file_name: Option<&str>) -> &'static str {
    let lower = file_name
        .and_then(|n| n.rsplit('.').next())
        .unwrap_or("")
        .to_ascii_lowercase();
    match lower.as_str() {
        "wav" => "wav",
        "mp3" => "mp3",
        "m4a" | "mp4" => "m4a",
        "aac" => "aac",
        "flac" => "flac",
        "ogg" => "ogg",
        "opus" => "opus",
        "webm" => "webm",
        _ => "bin",
    }
}

fn probe_audio_duration_secs(path: &PathBuf) -> Result<f64, String> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(path)
        .output()
        .map_err(|e| format!("ffprobe 不可用，无法校验音频时长: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("无法解析音频文件时长: {}", stderr.trim()));
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    s.parse::<f64>()
        .ok()
        .filter(|d| d.is_finite() && *d > 0.0)
        .ok_or_else(|| "无法解析有效的音频时长".to_string())
}

fn transcode_to_wav(src: &PathBuf, dst: &PathBuf, sample_rate: u32, pad_tail_ms: Option<u32>) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(src)
        .args(["-ac", "1", "-ar", &sample_rate.to_string()]);
    if let Some(ms) = pad_tail_ms {
        let sec = (ms as f64) / 1000.0;
        cmd.args(["-af", &format!("apad=pad_dur={sec:.2}")]);
    }
    // Strip container metadata chunks (LIST/INFO) so output is a clean deterministic 44-byte WAV header.
    cmd.args(["-map_metadata", "-1", "-fflags", "+bitexact", "-c:a", "pcm_s16le"])
        .arg(dst);
    let out = cmd.output().map_err(|e| format!("ffmpeg 转码不可用: {e}"))?;
    if !out.status.success() || !dst.is_file() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("音频转码失败: {}", stderr.trim()));
    }
    std::fs::read(dst).map_err(|e| format!("读取转码后音频失败: {e}"))
}

fn normalize_and_transcode_audio(
    raw_bytes: &[u8],
    ext: &str,
    need_16k_for_asr: bool,
) -> Result<(Vec<u8>, Option<Vec<u8>>, f64), String> {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = ENROLL_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let stem = next_enroll_tmp_stem(ts, seq);
    let tmp_dir = std::env::temp_dir().join("agent-react-voice-enroll");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let src = tmp_dir.join(format!("{stem}.{ext}"));
    let dst_24k = tmp_dir.join(format!("{stem}_24k.wav"));
    let dst_16k = tmp_dir.join(format!("{stem}_16k.wav"));

    let res = (|| -> Result<(Vec<u8>, Option<Vec<u8>>, f64), String> {
        std::fs::write(&src, raw_bytes).map_err(|e| format!("写入临时音频失败: {e}"))?;
        let duration = probe_audio_duration_secs(&src)?;
        validate_ref_audio_duration(duration)?;
        // Pad ~0.35s tail silence on the 24kHz mono reference WAV to reduce ICL boundary artifacts.
        let wav_24k = transcode_to_wav(&src, &dst_24k, 24_000, Some(350))?;
        let wav_16k = if need_16k_for_asr {
            Some(transcode_to_wav(&src, &dst_16k, 16_000, None)?)
        } else {
            None
        };
        Ok((wav_24k, wav_16k, duration))
    })();

    let _ = std::fs::remove_file(&src);
    let _ = std::fs::remove_file(&dst_24k);
    let _ = std::fs::remove_file(&dst_16k);
    res
}

impl GatewayApp {
    pub(crate) async fn handle_voice_enroll(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_UNAVAILABLE", "PostgreSQL 不可用"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let Some(tts_base) = self
            .config
            .cosyvoice_endpoint
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        else {
            return HttpResponse::error(
                503,
                "SPEECH_MODEL_UNAVAILABLE",
                "本地语音合成服务未配置，无法创建克隆音色",
            );
        };

        let content_type = req.header("content-type").unwrap_or("");
        let Some(boundary) = extract_multipart_boundary(content_type) else {
            return HttpResponse::error(
                400,
                "INVALID_MULTIPART",
                "请使用 multipart/form-data 上传音色参考音频",
            );
        };
        let raw_payload = if !req.raw_body.is_empty() {
            req.raw_body.as_slice()
        } else {
            req.body.as_bytes()
        };
        let parsed = match parse_multipart_form_data(raw_payload, &boundary) {
            Ok(p) => p,
            Err(e) => return HttpResponse::error(400, "INVALID_MULTIPART", &e),
        };

        let name = parsed
            .fields
            .get("name")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("")
            .chars()
            .take(80)
            .collect::<String>();
        if name.is_empty() {
            return HttpResponse::error(400, "INVALID_VOICE_NAME", "请输入音色名称");
        }
        let mut ref_text = parsed
            .fields
            .get("ref_text")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let language = parsed
            .fields
            .get("language")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("Chinese")
            .chars()
            .take(32)
            .collect::<String>();
        if parsed.file_bytes.is_empty() {
            return HttpResponse::error(400, "EMPTY_AUDIO", "请先选择参考音频文件");
        }
        if parsed.file_bytes.len() > MAX_ENROLL_AUDIO_BYTES {
            return HttpResponse::error(413, "AUDIO_TOO_LARGE", "参考音频文件不能超过 12 MB");
        }

        let ext = sanitize_audio_ext(parsed.file_name.as_deref());
        let need_asr = ref_text.is_empty();
        let file_bytes = parsed.file_bytes;
        let transcode_res = tokio::task::spawn_blocking(move || {
            normalize_and_transcode_audio(&file_bytes, ext, need_asr)
        })
        .await;
        let (wav_24k, wav_16k_opt, _duration_secs) = match transcode_res {
            Ok(Ok(v)) => v,
            Ok(Err(msg)) => return HttpResponse::error(400, "INVALID_AUDIO", &msg),
            Err(e) => return HttpResponse::error(500, "TRANSCODE_ERROR", &e.to_string()),
        };

        if ref_text.is_empty() {
            let Some(wav_16k) = wav_16k_opt else {
                return HttpResponse::error(400, "REF_TEXT_REQUIRED", "请填写参考音频对应的文字内容");
            };
            let b64_16k = base64_encode(&wav_16k);
            let asr_body = format!(r#"{{"pcm_16k_base64":{}}}"#, json_string(&b64_16k));
            match self.pstn_client().transcribe_pcm_16k(&asr_body).await {
                Ok(r) if r.is_success() => {
                    if let Ok(v) = parse_json(&r.text_lossy()) {
                        ref_text = v.get_str("text").unwrap_or("").trim().to_string();
                    }
                }
                Ok(r) => {
                    eprintln!("[voice-enroll] SenseVoice ASR failed (HTTP {}): {}", r.status, r.text_lossy());
                }
                Err(e) => {
                    eprintln!("[voice-enroll] SenseVoice ASR unavailable: {e}");
                }
            }
            if ref_text.is_empty() {
                return HttpResponse::error(
                    400,
                    "REF_TEXT_REQUIRED",
                    "自动识别参考音频文字失败或为空，请手动填写参考文本后重试",
                );
            }
        }

        let short_tag = format!("{:x}", unix_now_secs());
        let nanos_tail = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| (d.subsec_nanos() & 0xffff) as u16)
            .unwrap_or(0);
        let upstream_voice_id = format!("u{uid}_{short_tag}{nanos_tail:04x}");
        let object_key = format!("voice-clones/{uid}/{upstream_voice_id}.wav");
        let ref_audio_uri = if let Some(ref minio) = self.minio_s3 {
            match minio
                .put_object(
                    &self.config.minio_voice_bucket,
                    &object_key,
                    "audio/wav",
                    &wav_24k,
                )
                .await
            {
                Ok(()) => Some(format!(
                    "minio://{}/{}",
                    self.config.minio_voice_bucket, object_key
                )),
                Err(e) => {
                    eprintln!("[voice-enroll] MinIO put_object failed ({object_key}): {e}");
                    None
                }
            }
        } else {
            None
        };

        let reg_url = format!("{}/speakers/register", tts_base.trim_end_matches('/'));
        let bearer = format!("Bearer {}", self.config.app_secret_key);
        let reg_body =
            build_register_speaker_payload(&upstream_voice_id, &ref_text, &language, &wav_24k);
        match crate::infra::internal_http::post_bytes(
            &reg_url,
            &[
                ("Content-Type", "application/json"),
                ("Authorization", &bearer),
            ],
            reg_body.as_bytes(),
            Duration::from_secs(60),
        )
        .await
        {
            Ok(r) if r.is_success() => {}
            Ok(r) => {
                return HttpResponse::error(
                    502,
                    "TTS_REGISTER_FAILED",
                    &format!("语音引擎注册音色失败: {}", r.text_lossy()),
                );
            }
            Err(e) => {
                return HttpResponse::error(
                    503,
                    "SPEECH_MODEL_UNAVAILABLE",
                    &format!("连接本地语音合成服务失败: {e}"),
                );
            }
        }

        self.redis_cache.invalidate(COSYVOICE_SPEAKERS_CACHE_KEY).await;

        let model_id = format!("local:cosyvoice2:{upstream_voice_id}");
        let rec = match voice_pg::create_voice_profile(
            pg,
            uid,
            &model_id,
            &name,
            &upstream_voice_id,
            ref_audio_uri.as_deref(),
            None,
            "ready",
        )
        .await
        {
            Ok(r) => r,
            Err(e) => {
                // Compensate by unregistering the newly hot-loaded speaker so no orphan remains in TTS gateway.
                let unreg_url = format!("{}/speakers/unregister", tts_base.trim_end_matches('/'));
                let unreg_body = build_unregister_speaker_payload(&upstream_voice_id);
                if let Err(comp_err) = crate::infra::internal_http::post_bytes(
                    &unreg_url,
                    &[
                        ("Content-Type", "application/json"),
                        ("Authorization", &bearer),
                    ],
                    unreg_body.as_bytes(),
                    Duration::from_secs(15),
                )
                .await
                {
                    eprintln!(
                        "[voice-enroll] compensating unregister failed for {upstream_voice_id}: {comp_err}"
                    );
                }
                self.redis_cache.invalidate(COSYVOICE_SPEAKERS_CACHE_KEY).await;
                return HttpResponse::error(500, "DB_ERROR", &e);
            }
        };

        HttpResponse::json(
            201,
            format!(
                r#"{{"id":{},"model_id":{},"name":{},"status":{},"is_local":true,"language":{},"sample_rate":24000,"ref_text":{}}}"#,
                json_string(&rec.id),
                json_string(&rec.model_id),
                json_string(&rec.name),
                json_string(&rec.status),
                json_string(&language),
                json_string(&ref_text),
            ),
        )
    }

    pub(crate) async fn resolve_user_voice_target(&self, user_id: &str, raw_voice_id: &str) -> String {
        let trimmed = raw_voice_id.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("local:")
            || trimmed.starts_with("zh-")
        {
            return trimmed.to_string();
        }
        let (Some(ref pg), Ok(uid)) = (self.pg.as_ref(), user_id.trim().parse::<i64>()) else {
            return trimmed.to_string();
        };
        if let Ok(profiles) = voice_pg::list_voice_profiles(pg, uid).await {
            if let Some(found) = profiles.into_iter().find(|p| p.id == trimmed && p.status == "ready") {
                return format!("local:cosyvoice2:{}", found.upstream_voice_id);
            }
        }
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_user_private_speaker_id_distinguishes_tenant_clones_from_shared_voices() {
        assert!(is_user_private_speaker_id("u1_abc123"));
        assert!(is_user_private_speaker_id("u998877_6789abcd"));
        assert!(!is_user_private_speaker_id("my_voice"));
        assert!(!is_user_private_speaker_id("u_abc123"));
        assert!(!is_user_private_speaker_id("u12a_abc"));
        assert!(!is_user_private_speaker_id("u12_"));
        assert!(!is_user_private_speaker_id(""));
    }

    #[test]
    fn sanitize_audio_ext_maps_known_extensions_and_falls_back_to_bin() {
        assert_eq!(sanitize_audio_ext(Some("clip.WAV")), "wav");
        assert_eq!(sanitize_audio_ext(Some("voice.note.mp4")), "m4a");
        assert_eq!(sanitize_audio_ext(Some("sample.opus")), "opus");
        assert_eq!(sanitize_audio_ext(Some("malicious.sh")), "bin");
        assert_eq!(sanitize_audio_ext(None), "bin");
    }

    #[test]
    fn base64_encode_matches_rfc4648_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn validate_ref_audio_duration_enforces_3s_to_30s_bounds() {
        assert!(validate_ref_audio_duration(3.0).is_ok());
        assert!(validate_ref_audio_duration(12.5).is_ok());
        assert!(validate_ref_audio_duration(30.0).is_ok());
        assert!(validate_ref_audio_duration(2.99).unwrap_err().contains("过短"));
        assert!(validate_ref_audio_duration(30.01).unwrap_err().contains("过长"));
        assert!(validate_ref_audio_duration(f64::NAN).is_err());
    }

    #[test]
    fn next_enroll_tmp_stem_and_gateway_payloads_are_unique_and_valid_json() {
        let s1 = next_enroll_tmp_stem(1_700_000_000, 0);
        let s2 = next_enroll_tmp_stem(1_700_000_000, 1);
        assert_ne!(s1, s2);
        assert_eq!(s1, "enroll_1700000000_0");

        let reg = parse_json(&build_register_speaker_payload(
            "u7_deadbeef",
            "你好\"世界\"",
            "Chinese",
            b"RIFF",
        ))
        .expect("register payload must be valid JSON");
        assert_eq!(reg.get_str("speaker_id"), Some("u7_deadbeef"));
        assert_eq!(reg.get_str("ref_text"), Some("你好\"世界\""));
        assert_eq!(reg.get_str("language"), Some("Chinese"));
        assert_eq!(reg.get_str("ref_audio_base64"), Some("UklGRg=="));

        let unreg = parse_json(&build_unregister_speaker_payload("u7_deadbeef"))
            .expect("unregister payload must be valid JSON");
        assert_eq!(unreg.get_str("speaker_id"), Some("u7_deadbeef"));
    }
}
