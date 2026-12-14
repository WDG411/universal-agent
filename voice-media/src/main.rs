use std::env;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

use voice_media::asr_pipeline::{AsrMode, AsrPipelineFactory};
use voice_media::asr_sensevoice::{OfflineAsrEngine, SenseVoiceOfflineAsr};
use voice_media::asr_streaming::{SherpaStreamingAsr, StreamingAsrEngine};
use voice_media::sherpa_ffi::SherpaRuntime;
use voice_media::vad_silero::{SileroVadConfig, SileroVadFactory};
use voice_media::audio::{
    compute_rms, resample_16k_to_24k, FadeEnvelope, RingAudioBuffer, DEFAULT_FRAME_SAMPLES_16K,
    DEFAULT_FRAME_SAMPLES_24K, DEFAULT_PREROLL_MS, OUTPUT_SAMPLE_RATE_HZ,
};
use voice_media::livekit_bridge::{AudioFramePump, LiveKitRoomConfig};
use voice_media::rtc_engine::{
    JoinSessionRequest, LeaveSessionRequest, VoiceEngine, VoiceEngineConfig,
};
use voice_media::signaling::{SignalingPayload, VoiceSignalingEvent};
use voice_media::turn::{BargeInAction, BargeInController, TurnConfig};
use voice_media::vad::{
    EnergyAcousticVad, HeuristicSemanticTurnDetector, TurnBoundaryConfig, TurnBoundaryEvent,
    TurnBoundaryTracker,
};

const DEFAULT_SERVE_BIND: &str = "127.0.0.1:19890";

#[derive(Debug, Clone, PartialEq, Eq)]
enum RunMode {
    Check,
    Serve {
        bind_addr: String,
        max_requests: Option<usize>,
    },
}

fn parse_cli_args(args: &[String]) -> Result<RunMode, String> {
    let mut mode = RunMode::Check;
    let mut bind_addr = env::var("VOICE_MEDIA_BIND").unwrap_or_else(|_| DEFAULT_SERVE_BIND.to_string());
    let mut max_requests: Option<usize> = None;

    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--check" => {
                mode = RunMode::Check;
            }
            "--serve" => {
                mode = RunMode::Serve {
                    bind_addr: bind_addr.clone(),
                    max_requests,
                };
            }
            "--bind" => {
                i += 1;
                if i >= args.len() {
                    return Err(String::from("--bind requires an address (e.g. 127.0.0.1:18201)"));
                }
                bind_addr = args[i].clone();
            }
            "--max-requests" => {
                i += 1;
                if i >= args.len() {
                    return Err(String::from("--max-requests requires a positive integer"));
                }
                let n = args[i]
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --max-requests value '{}'", args[i]))?;
                max_requests = Some(n);
            }
            other => {
                return Err(format!("unknown argument '{}'", other));
            }
        }
        i += 1;
    }

    if let RunMode::Serve { .. } = mode {
        Ok(RunMode::Serve {
            bind_addr,
            max_requests,
        })
    } else {
        Ok(RunMode::Check)
    }
}

fn run_startup_self_check() -> Result<(), String> {
    let mut ring = RingAudioBuffer::default_preroll_16k();
    let frame_16k = vec![8_000i16; DEFAULT_FRAME_SAMPLES_16K];
    ring.push_frame(&frame_16k);
    if ring.len() != DEFAULT_FRAME_SAMPLES_16K || compute_rms(&frame_16k) <= 0.0 {
        return Err("audio ring buffer / RMS self-check failed".to_string());
    }
    let mut frame_24k = resample_16k_to_24k(&frame_16k);
    if frame_24k.len() != DEFAULT_FRAME_SAMPLES_24K {
        return Err("16k->24k resampler self-check failed".to_string());
    }
    let mut env = FadeEnvelope::default_output_24k();
    env.trigger_fade_out(30);
    env.apply_in_place(&mut frame_24k);

    let mut tracker = TurnBoundaryTracker::new(
        TurnBoundaryConfig::default(),
        EnergyAcousticVad::default(),
        HeuristicSemanticTurnDetector,
    );
    if tracker.process_frame(&frame_16k, 20, "你好。") != TurnBoundaryEvent::Speaking {
        return Err("VAD boundary tracker self-check failed".to_string());
    }

    let cfg = TurnConfig::default();
    let mut ctrl = BargeInController::new(cfg);
    ctrl.start_speaking();
    if ctrl.on_frame(20, true, false) != (BargeInAction::SoftPause { fade_out_ms: 30 }) {
        return Err("barge-in SoftPause self-check failed".to_string());
    }

    let ready = VoiceSignalingEvent::new(
        1,
        0,
        SignalingPayload::SessionReady {
            session_id: "self-check".to_string(),
            output_sample_rate: OUTPUT_SAMPLE_RATE_HZ,
        },
    );
    let encoded = ready.to_json();
    let decoded = VoiceSignalingEvent::from_json(&encoded).map_err(|e| e.to_string())?;
    if decoded != ready {
        return Err("signaling JSON round-trip self-check failed".to_string());
    }

    LiveKitRoomConfig::default()
        .validate()
        .map_err(|e| e.to_string())?;
    let mut pump = AudioFramePump::default_24k();
    pump.enqueue_pcm_24k(&frame_24k);
    if pump.pending_frames() != 1 {
        return Err("LiveKit AudioFramePump self-check failed".to_string());
    }

    Ok(())
}

fn init_asr_pipeline_factory() -> AsrPipelineFactory {
    let home = env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    let default_mode = AsrMode::parse(
        &env::var("VOICE_ASR_MODE").unwrap_or_else(|_| "dual".to_string()),
    );
    let lib_dir = env::var("SHERPA_ONNX_LIB_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(&home).join("local-asr/sherpa-c-api/lib"));

    let runtime = match SherpaRuntime::load(&lib_dir) {
        Ok(rt) => rt,
        Err(err) => {
            eprintln!(
                "[voice-media] SherpaRuntime unavailable (lib_dir={}): {}",
                lib_dir.display(),
                err
            );
            return AsrPipelineFactory::new(default_mode, None, None, None);
        }
    };

    // 1. Silero VAD v5 (optional, falls back to EnergyAcousticVad)
    let silero_path = env::var("SILERO_VAD_MODEL_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(&home).join("local-asr/models/silero-vad/silero_vad.onnx"));
    let vad_factory = if silero_path.is_file() {
        match SileroVadFactory::new(runtime.clone(), SileroVadConfig::new(silero_path.clone())) {
            Ok(f) => {
                println!(
                    "agent-react voice-media loaded Silero VAD v5 from {}",
                    silero_path.display()
                );
                Some(Arc::new(f))
            }
            Err(err) => {
                eprintln!("[voice-media] Silero VAD v5 load failed: {}", err);
                None
            }
        }
    } else {
        eprintln!(
            "[voice-media] Silero VAD v5 model not found ({}), using EnergyAcousticVad",
            silero_path.display()
        );
        None
    };

    // 2. Streaming ASR (Online Paraformer / Zipformer auto-detected)
    let streaming_asr_dir = env::var("VOICE_STREAMING_ASR_MODEL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(&home).join("local-asr/models/streaming-paraformer-bilingual-zh-en")
        });
    let streaming_asr: Option<Arc<dyn StreamingAsrEngine>> = if streaming_asr_dir.is_dir() {
        match SherpaStreamingAsr::load(runtime.clone(), &streaming_asr_dir, 4) {
            Ok(rec) => {
                println!(
                    "agent-react voice-media loaded Streaming ASR ({}) from {}",
                    rec.name(),
                    streaming_asr_dir.display()
                );
                Some(rec)
            }
            Err(err) => {
                eprintln!("[voice-media] Streaming ASR load failed: {}", err);
                None
            }
        }
    } else {
        None
    };

    // 3. Offline SenseVoiceSmall ASR (high-accuracy + punctuation + emotion)
    let sensevoice_dir = env::var("SENSEVOICE_MODEL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(&home).join("local-asr/models/sense-voice"));
    let offline_asr: Option<Arc<dyn OfflineAsrEngine>> = if sensevoice_dir.is_dir() {
        match SenseVoiceOfflineAsr::load(runtime.clone(), &sensevoice_dir, 4, "auto", true) {
            Ok(rec) => {
                println!(
                    "agent-react voice-media loaded SenseVoiceSmall from {}",
                    sensevoice_dir.display()
                );
                Some(rec)
            }
            Err(err) => {
                eprintln!("[voice-media] SenseVoiceSmall load failed: {}", err);
                None
            }
        }
    } else {
        None
    };

    AsrPipelineFactory::new(default_mode, vad_factory, streaming_asr, offline_asr)
}

async fn handle_http_connection(
    mut stream: TcpStream,
    engine: VoiceEngine,
    internal_secret: String,
) -> Result<(), String> {
    let (read_half, mut write_half) = stream.split();
    let mut reader = BufReader::new(read_half);

    const MAX_HEADER_LINES: usize = 64;
    const MAX_HTTP_BODY_BYTES: usize = 1024 * 1024;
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

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

async fn serve_on_listener(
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

fn main() {
    let args: Vec<String> = env::args().collect();
    let mode = match parse_cli_args(&args) {
        Ok(m) => m,
        Err(err) => {
            eprintln!("agent-react voice-media CLI error: {}", err);
            std::process::exit(2);
        }
    };

    if let Err(err) = run_startup_self_check() {
        eprintln!("agent-react voice-media self-check FAILED: {}", err);
        std::process::exit(1);
    }

    let cfg = TurnConfig::default();
    match mode {
        RunMode::Check => {
            println!(
                "agent-react voice-media ready (preroll={}ms, soft_pause_fade={}ms, confirm={}ms, short_silence={}ms, hard_silence={}ms, out={}Hz)",
                DEFAULT_PREROLL_MS,
                cfg.soft_pause_fade_ms,
                cfg.hard_cancel_confirm_ms,
                cfg.short_silence_ms,
                cfg.hard_silence_ms,
                OUTPUT_SAMPLE_RATE_HZ
            );
        }
        RunMode::Serve {
            bind_addr,
            max_requests,
        } => {
            let app_secret_key = env::var("APP_SECRET_KEY").unwrap_or_default();
            if app_secret_key.trim().is_empty() {
                eprintln!(
                    "agent-react voice-media FATAL: APP_SECRET_KEY must be set and non-empty in --serve mode"
                );
                std::process::exit(1);
            }

            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");

            rt.block_on(async move {
                let asr_factory = init_asr_pipeline_factory();
                let gateway_base_url = env::var("GATEWAY_BASE_URL")
                    .unwrap_or_else(|_| "http://127.0.0.1:18000".to_string());
                let cosyvoice_base_url = env::var("COSYVOICE_ENDPOINT")
                    .unwrap_or_else(|_| "http://127.0.0.1:19880".to_string());
                let turn_detector_url = env::var("TURN_DETECTOR_URL")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());

                let engine = VoiceEngine::new(VoiceEngineConfig {
                    gateway_base_url,
                    cosyvoice_base_url,
                    turn_detector_url,
                    app_secret_key: app_secret_key.clone(),
                    asr_factory,
                });

                let listener = match TcpListener::bind(&bind_addr).await {
                    Ok(l) => l,
                    Err(err) => {
                        eprintln!("agent-react voice-media bind '{}' FAILED: {}", bind_addr, err);
                        std::process::exit(1);
                    }
                };
                let local = listener
                    .local_addr()
                    .map(|a| a.to_string())
                    .unwrap_or(bind_addr);
                println!(
                    "agent-react voice-media listening on {} (preroll={}ms, out={}Hz, asr_ready={})",
                    local,
                    DEFAULT_PREROLL_MS,
                    OUTPUT_SAMPLE_RATE_HZ,
                    engine.asr_ready()
                );
                if let Err(err) =
                    serve_on_listener(listener, engine, app_secret_key, max_requests).await
                {
                    eprintln!("agent-react voice-media serve error: {}", err);
                    std::process::exit(1);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn send_raw_http(addr: std::net::SocketAddr, request: &str) -> String {
        let mut sock = std::net::TcpStream::connect(addr).unwrap();
        sock.write_all(request.as_bytes()).unwrap();
        let mut resp = String::new();
        sock.read_to_string(&mut resp).unwrap();
        resp
    }

    #[test]
    fn parses_check_and_serve_cli_modes() {
        let check = parse_cli_args(&[String::from("voice-media"), String::from("--check")]).unwrap();
        assert_eq!(check, RunMode::Check);

        let serve = parse_cli_args(&[
            String::from("voice-media"),
            String::from("--serve"),
            String::from("--bind"),
            String::from("127.0.0.1:0"),
            String::from("--max-requests"),
            String::from("4"),
        ])
        .unwrap();
        assert_eq!(
            serve,
            RunMode::Serve {
                bind_addr: String::from("127.0.0.1:0"),
                max_requests: Some(4),
            }
        );
    }

    #[test]
    fn serve_mode_handles_healthz_readyz_and_signaling_validation_on_loopback() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let (addr, server_handle) = rt.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let engine = VoiceEngine::new(VoiceEngineConfig {
                gateway_base_url: "http://127.0.0.1:18000".to_string(),
                cosyvoice_base_url: "http://127.0.0.1:19880".to_string(),
                turn_detector_url: None,
                app_secret_key: String::new(),
                asr_factory: AsrPipelineFactory::empty(),
            });
            let handle = tokio::spawn(async move {
                serve_on_listener(listener, engine, String::new(), Some(4))
                    .await
                    .unwrap()
            });
            (addr, handle)
        });

        let r_health = send_raw_http(addr, "GET /healthz HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(r_health.starts_with("HTTP/1.1 200 OK"));
        assert!(r_health.contains("\"service\":\"voice-media\""));
        assert!(r_health.contains("\"output_sample_rate\":24000"));

        let r_ready = send_raw_http(addr, "GET /readyz HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(r_ready.starts_with("HTTP/1.1 200 OK"));
        assert!(r_ready.contains("\"status\":\"ready\""));

        let ev = VoiceSignalingEvent::new(
            7,
            1_700_000_000_100,
            SignalingPayload::ResumePlayback {
                turn_id: String::from("t-7"),
            },
        );
        let payload = ev.to_json();
        let req_valid = format!(
            "POST /v1/signaling/validate HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            payload.len(),
            payload
        );
        let r_valid = send_raw_http(addr, &req_valid);
        assert!(r_valid.starts_with("HTTP/1.1 200 OK"));
        assert!(r_valid.contains("\"resume_playback\""));

        let bad = "{not-json";
        let req_bad = format!(
            "POST /v1/signaling/validate HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            bad.len(),
            bad
        );
        let r_bad = send_raw_http(addr, &req_bad);
        assert!(r_bad.starts_with("HTTP/1.1 400 Bad Request"));

        let handled = rt.block_on(server_handle).unwrap();
        assert_eq!(handled, 4);
    }
}
