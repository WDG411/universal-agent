//! Internal loopback HTTP control plane (`:18201`): `/healthz`, `/readyz`, `/v1/sessions/*`, `/v1/asr/transcribe`.

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

use voice_media::audio::{DEFAULT_PREROLL_MS, OUTPUT_SAMPLE_RATE_HZ};
use voice_media::rtc::{JoinSessionRequest, LeaveSessionRequest, VoiceEngine};
use voice_media::signaling::VoiceSignalingEvent;

use crate::bootstrap::run_startup_self_check;

pub(crate) async fn handle_http_connection(
    mut stream: TcpStream,
    engine: VoiceEngine,
    internal_secret: String,
) -> Result<(), String> {
    let (read_half, mut write_half) = stream.split();
    let mut reader = BufReader::new(read_half);

    const MAX_HEADER_LINES: usize = 64;
    const MAX_HTTP_BODY_BYTES: usize = 2 * 1024 * 1024;
    const HTTP_IO_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

    let mut req_line = String::new();
    let n = tokio::time::timeout(HTTP_IO_TIMEOUT, reader.read_line(&mut req_line))
        .await
        .map_err(|_| "request line read timeout".to_string())?
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Ok(());
    }

    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("/");
    let path = raw_path.split('?').next().unwrap_or("/");

    let mut content_len: usize = 0;
    let mut auth_header = String::new();
    let mut header_count: usize = 0;
    loop {
        let mut line = String::new();
        let read_len = tokio::time::timeout(HTTP_IO_TIMEOUT, reader.read_line(&mut line))
            .await
            .map_err(|_| "request header read timeout".to_string())?
            .map_err(|e| e.to_string())?;
        if read_len == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        header_count += 1;
        if header_count > MAX_HEADER_LINES {
            let err_body = r#"{"status":"error","error":"too many headers"}"#;
            let resp = format!(
                "HTTP/1.1 431 Request Header Fields Too Large\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                err_body.len(),
                err_body
            );
            let _ = write_half.write_all(resp.as_bytes()).await;
            let _ = write_half.flush().await;
            return Ok(());
        }
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("content-length:") {
            content_len = rest.trim().parse::<usize>().unwrap_or(0);
        } else if lower.starts_with("x-internal-secret:") {
            if let Some((_, val)) = line.split_once(':') {
                auth_header = val.trim().to_string();
            }
        }
    }

    if content_len > MAX_HTTP_BODY_BYTES {
        let err_body = r#"{"status":"error","error":"payload too large"}"#;
        let resp = format!(
            "HTTP/1.1 413 Payload Too Large\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            err_body.len(),
            err_body
        );
        let _ = write_half.write_all(resp.as_bytes()).await;
        let _ = write_half.flush().await;
        return Ok(());
    }

    let mut body = vec![0u8; content_len];
    if !body.is_empty() {
        tokio::time::timeout(HTTP_IO_TIMEOUT, reader.read_exact(&mut body))
            .await
            .map_err(|_| "request body read timeout".to_string())?
            .map_err(|e| e.to_string())?;
    }

    let (status_line, resp_body) = match (method, path) {
        ("GET", "/health") | ("GET", "/healthz") => (
            "HTTP/1.1 200 OK",
            {
                let f = engine.asr_factory();
                format!(
                    "{{\"status\":\"ok\",\"service\":\"voice-media\",\"output_sample_rate\":{},\"preroll_ms\":{},\"asr_ready\":{},\"vad_engine\":\"{}\",\"default_asr_mode\":\"{}\",\"streaming_asr_ready\":{},\"sensevoice_ready\":{},\"active_sessions\":{}}}",
                    OUTPUT_SAMPLE_RATE_HZ,
                    DEFAULT_PREROLL_MS,
                    engine.asr_ready(),
                    f.vad_name(),
                    f.resolve_mode(None).as_str(),
                    f.streaming_asr_ready(),
                    f.sensevoice_ready(),
                    engine.active_sessions(),
                )
            },
        ),
        ("GET", "/readyz") => match run_startup_self_check() {
            Ok(()) => (
                "HTTP/1.1 200 OK",
                format!(
                    "{{\"status\":\"ready\",\"service\":\"voice-media\",\"output_sample_rate\":{},\"asr_ready\":{},\"active_sessions\":{}}}",
                    OUTPUT_SAMPLE_RATE_HZ,
                    engine.asr_ready(),
                    engine.active_sessions(),
                ),
            ),
            Err(err) => (
                "HTTP/1.1 503 Service Unavailable",
                format!("{{\"status\":\"error\",\"message\":\"{}\"}}", err.replace('"', "'")),
            ),
        },
        ("POST", "/v1/signaling/validate") => {
            let text = String::from_utf8_lossy(&body);
            match VoiceSignalingEvent::from_json(&text) {
                Ok(ev) => ("HTTP/1.1 200 OK", ev.to_json()),
                Err(err) => (
                    "HTTP/1.1 400 Bad Request",
                    format!(
                        "{{\"status\":\"invalid\",\"error\":\"{}\"}}",
                        err.to_string().replace('"', "'")
                    ),
                ),
            }
        }
        ("POST", "/v1/sessions/join") => {
            if internal_secret.is_empty()
                || !constant_time_eq(auth_header.as_bytes(), internal_secret.as_bytes())
            {
                (
                    "HTTP/1.1 401 Unauthorized",
                    "{\"status\":\"unauthorized\"}".to_string(),
                )
            } else {
                match serde_json::from_slice::<JoinSessionRequest>(&body) {
                    Ok(req) => {
                        let resp = engine.spawn_session(req);
                        (
                            "HTTP/1.1 200 OK",
                            serde_json::to_string(&resp).unwrap_or_else(|_| "{\"status\":\"joining\"}".to_string()),
                        )
                    }
                    Err(err) => (
                        "HTTP/1.1 400 Bad Request",
                        format!(
                            "{{\"status\":\"invalid\",\"error\":{}}}",
                            serde_json::to_string(&err.to_string()).unwrap_or_else(|_| "\"bad json\"".to_string())
                        ),
                    ),
                }
            }
        }
        ("POST", "/v1/sessions/leave") => {
            if internal_secret.is_empty()
                || !constant_time_eq(auth_header.as_bytes(), internal_secret.as_bytes())
            {
                (
                    "HTTP/1.1 401 Unauthorized",
                    "{\"status\":\"unauthorized\"}".to_string(),
                )
            } else {
                match serde_json::from_slice::<LeaveSessionRequest>(&body) {
                    Ok(req) => {
                        let removed = engine.leave_session(&req.room_name);
                        (
                            "HTTP/1.1 200 OK",
                            format!("{{\"status\":\"ok\",\"removed\":{}}}", removed),
                        )
                    }
                    Err(err) => (
                        "HTTP/1.1 400 Bad Request",
                        format!(
                            "{{\"status\":\"invalid\",\"error\":{}}}",
                            serde_json::to_string(&err.to_string()).unwrap_or_else(|_| "\"bad json\"".to_string())
                        ),
                    ),
                }
            }
        }
        ("POST", "/v1/asr/transcribe") => {
            if internal_secret.is_empty()
                || !constant_time_eq(auth_header.as_bytes(), internal_secret.as_bytes())
            {
                (
                    "HTTP/1.1 401 Unauthorized",
                    "{\"status\":\"unauthorized\"}".to_string(),
                )
            } else {
                handle_asr_transcribe(&engine, &body).await
            }
        }
        _ => (
            "HTTP/1.1 404 Not Found",
            String::from("{\"status\":\"not_found\"}"),
        ),
    };

    let response = format!(
        "{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        status_line,
        resp_body.len(),
        resp_body
    );
    write_half
        .write_all(response.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    write_half.flush().await.map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(serde::Deserialize)]
pub(crate) struct TranscribeRequest {
    #[serde(default)]
    pcm_16k_base64: String,
    #[serde(default)]
    audio_base64: String,
}

pub(crate) fn decode_base64_bytes(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return Err("invalid base64 character".to_string()),
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Ok(out)
}

fn extract_wav_data_payload(raw: &[u8]) -> Result<&[u8], String> {
    if raw.len() < 12 || &raw[0..4] != b"RIFF" || &raw[8..12] != b"WAVE" {
        return Ok(raw);
    }
    let mut pos: usize = 12;
    while pos + 8 <= raw.len() {
        let chunk_id = &raw[pos..pos + 4];
        let chunk_size =
            u32::from_le_bytes([raw[pos + 4], raw[pos + 5], raw[pos + 6], raw[pos + 7]]) as usize;
        let payload_start = pos + 8;
        if chunk_id == b"data" {
            let payload_end = if chunk_size == 0
                || chunk_size == u32::MAX as usize
                || payload_start.saturating_add(chunk_size) > raw.len()
            {
                raw.len()
            } else {
                payload_start + chunk_size
            };
            return Ok(&raw[payload_start..payload_end]);
        }
        // RIFF chunks are padded to even byte boundaries.
        let padded = chunk_size.saturating_add(chunk_size & 1);
        pos = match payload_start.checked_add(padded) {
            Some(next) if next > pos => next,
            _ => break,
        };
    }
    Err("无效的 WAV 音频头：缺少 data 块".to_string())
}

pub(crate) fn decode_pcm16le_16k(raw: &[u8]) -> Result<Vec<i16>, String> {
    let pcm_bytes = extract_wav_data_payload(raw)?;
    if pcm_bytes.len() < 320 {
        return Err("音频过短，请再说一次".to_string());
    }
    let usable = pcm_bytes.len() & !1usize;
    let mut samples = Vec::with_capacity(usable / 2);
    for chunk in pcm_bytes[..usable].chunks_exact(2) {
        samples.push(i16::from_le_bytes([chunk[0], chunk[1]]));
    }
    Ok(samples)
}

pub(crate) async fn handle_asr_transcribe(engine: &VoiceEngine, body: &[u8]) -> (&'static str, String) {
    let req = match serde_json::from_slice::<TranscribeRequest>(body) {
        Ok(r) => r,
        Err(err) => {
            return (
                "HTTP/1.1 400 Bad Request",
                serde_json::json!({ "status": "invalid", "error": err.to_string() }).to_string(),
            );
        }
    };
    let b64 = if !req.pcm_16k_base64.trim().is_empty() {
        req.pcm_16k_base64.trim()
    } else {
        req.audio_base64.trim()
    };
    if b64.is_empty() {
        return (
            "HTTP/1.1 400 Bad Request",
            serde_json::json!({ "status": "invalid", "error": "pcm_16k_base64 is required" })
                .to_string(),
        );
    }
    let raw = match decode_base64_bytes(b64) {
        Ok(b) => b,
        Err(err) => {
            return (
                "HTTP/1.1 400 Bad Request",
                serde_json::json!({ "status": "invalid", "error": err }).to_string(),
            );
        }
    };
    let samples = match decode_pcm16le_16k(&raw) {
        Ok(s) => s,
        Err(err) => {
            return (
                "HTTP/1.1 400 Bad Request",
                serde_json::json!({ "status": "invalid", "error": err }).to_string(),
            );
        }
    };
    let duration_ms = (samples.len() as u64).saturating_mul(1000) / 16_000;
    let Some(offline_asr) = engine.asr_factory().offline_asr.clone() else {
        return (
            "HTTP/1.1 503 Service Unavailable",
            serde_json::json!({ "status": "unavailable", "error": "SenseVoice ASR 未就绪" })
                .to_string(),
        );
    };
    let t0 = std::time::Instant::now();
    match tokio::task::spawn_blocking(move || offline_asr.transcribe_pcm_16k(&samples)).await {
        Ok(Ok(res)) => (
            "HTTP/1.1 200 OK",
            serde_json::json!({
                "text": res.text.trim(),
                "lang": res.lang,
                "emotion": res.emotion,
                "duration_ms": duration_ms,
                "asr_ms": t0.elapsed().as_millis() as u64,
            })
            .to_string(),
        ),
        Ok(Err(err)) => (
            "HTTP/1.1 500 Internal Server Error",
            serde_json::json!({ "status": "error", "error": err }).to_string(),
        ),
        Err(err) => (
            "HTTP/1.1 500 Internal Server Error",
            serde_json::json!({ "status": "error", "error": err.to_string() }).to_string(),
        ),
    }
}

pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub(crate) async fn serve_on_listener(
    listener: TcpListener,
    engine: VoiceEngine,
    internal_secret: String,
    max_requests: Option<usize>,
) -> Result<usize, String> {
    let mut handled: usize = 0;
    loop {
        let (stream, _) = listener.accept().await.map_err(|e| e.to_string())?;
        let eng = engine.clone();
        let sec = internal_secret.clone();
        if max_requests.is_some() {
            handle_http_connection(stream, eng, sec).await?;
        } else {
            tokio::spawn(async move {
                if let Err(err) = handle_http_connection(stream, eng, sec).await {
                    eprintln!("[voice-media] http connection error: {}", err);
                }
            });
        }
        handled += 1;
        if let Some(limit) = max_requests {
            if handled >= limit {
                break;
            }
        }
    }
    Ok(handled)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_wav(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        for (id, payload) in chunks {
            body.extend_from_slice(*id);
            body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            body.extend_from_slice(payload);
            if payload.len() % 2 == 1 {
                body.push(0);
            }
        }
        let mut out = Vec::with_capacity(12 + body.len());
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&((4 + body.len()) as u32).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn decode_pcm16le_16k_parses_standard_44b_and_extended_list_info_wav_without_header_garbage() {
        let pcm: Vec<i16> = (0..200).map(|i| (i * 17) as i16).collect();
        let pcm_bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
        let fmt_chunk = [0u8; 16];

        // 1. Standard 44-byte WAV
        let std_wav = build_wav(&[(b"fmt ", &fmt_chunk), (b"data", &pcm_bytes)]);
        assert_eq!(decode_pcm16le_16k(&std_wav).unwrap(), pcm);

        // 2. ffmpeg-style WAV with LIST/INFO metadata chunk (odd-sized to also test RIFF padding)
        let list_info = b"INFOISFT\x0d\x00\x00\x00Lavf61.7.100\x00"; // 25 bytes (odd!)
        let ext_wav = build_wav(&[
            (b"fmt ", &fmt_chunk),
            (b"LIST", list_info),
            (b"data", &pcm_bytes),
        ]);
        assert_eq!(decode_pcm16le_16k(&ext_wav).unwrap(), pcm);

        // 3. Raw PCM16LE without RIFF header
        assert_eq!(decode_pcm16le_16k(&pcm_bytes).unwrap(), pcm);
    }

    #[test]
    fn decode_pcm16le_16k_rejects_short_audio_and_wav_without_data_chunk() {
        assert!(decode_pcm16le_16k(&[0u8; 100]).is_err());
        let no_data_wav = build_wav(&[(b"fmt ", &[0u8; 16])]);
        let err = decode_pcm16le_16k(&no_data_wav).unwrap_err();
        assert!(err.contains("data"));
    }

    #[test]
    fn decode_base64_and_constant_time_eq_handle_standard_and_invalid_inputs() {
        assert_eq!(decode_base64_bytes("SGVsbG8=").unwrap(), b"Hello");
        assert!(decode_base64_bytes("bad*char").is_err());
        assert!(constant_time_eq(b"secret123", b"secret123"));
        assert!(!constant_time_eq(b"secret123", b"secret124"));
        assert!(!constant_time_eq(b"short", b"longer"));
    }
}

