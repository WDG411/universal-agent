use std::env;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

use voice_media::asr_pipeline::{AsrMode, AsrPipelineFactory, TurnAsrPipeline};
use voice_media::asr_sensevoice::{OfflineAsrEngine, SenseVoiceOfflineAsr};
use voice_media::asr_streaming::{SherpaStreamingAsr, StreamingAsrEngine};
use voice_media::audio::{
    compute_rms, resample_16k_to_24k, FadeEnvelope, RingAudioBuffer, DEFAULT_FRAME_SAMPLES_16K,
    DEFAULT_FRAME_SAMPLES_24K, DEFAULT_PREROLL_MS, OUTPUT_SAMPLE_RATE_HZ,
};
use voice_media::denoiser::{DenoiserScope, GtcrnDenoiserConfig, GtcrnDenoiserFactory};
use voice_media::playback::PlaybackBuffer;
use voice_media::replay::{load_wav_file_16k, run_offline_replay, ReplayOptions, ReplayReport};
use voice_media::rtc::{
    JoinSessionRequest, LeaveSessionRequest, VoiceEngine, VoiceEngineConfig,
};
use voice_media::sherpa_ffi::SherpaRuntime;
use voice_media::signaling::{SignalingPayload, VoiceSignalingEvent};
use voice_media::turn::{BargeInAction, BargeInController, TurnConfig};
use voice_media::turn_detector::DualTurnDetectorClient;
use voice_media::vad::EnergyAcousticVad;
use voice_media::vad_silero::{SileroVadConfig, SileroVadFactory, VadEngineKind};

const DEFAULT_SERVE_BIND: &str = "127.0.0.1:19890";

#[derive(Debug, Clone, PartialEq, Eq)]
struct ReplayCliArgs {
    wav_path: PathBuf,
    compare: bool,
    vad_override: Option<VadEngineKind>,
    denoiser_override: Option<DenoiserScope>,
    asr_mode: Option<AsrMode>,
    simulate_speaking: bool,
    is_pstn: bool,
    turn_detector_url: Option<String>,
    last_assistant_text: Option<String>,
    json: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RunMode {
    Check,
    Serve {
        bind_addr: String,
        max_requests: Option<usize>,
    },
    Replay(ReplayCliArgs),
}

fn parse_cli_args(args: &[String]) -> Result<RunMode, String> {
    let mut mode = RunMode::Check;
    let mut bind_addr = env::var("VOICE_MEDIA_BIND").unwrap_or_else(|_| DEFAULT_SERVE_BIND.to_string());
    let mut max_requests: Option<usize> = None;
    let mut replay_wav: Option<PathBuf> = None;
    let mut compare = false;
    let mut vad_override: Option<VadEngineKind> = None;
    let mut denoiser_override: Option<DenoiserScope> = None;
    let mut asr_mode: Option<AsrMode> = None;
    let mut simulate_speaking = false;
    let mut is_pstn = false;
    let mut turn_detector_url: Option<String> = None;
    let mut last_assistant_text: Option<String> = None;
    let mut json = false;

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
            "--replay" => {
                i += 1;
                if i >= args.len() {
                    return Err(String::from("--replay requires a WAV file path"));
                }
                replay_wav = Some(PathBuf::from(&args[i]));
            }
            "--compare" => {
                compare = true;
            }
            "--vad" => {
                i += 1;
                if i >= args.len() {
                    return Err(String::from("--vad requires 'silero' or 'ten-vad'"));
                }
                vad_override = Some(VadEngineKind::parse(&args[i]));
            }
            "--denoiser" => {
                i += 1;
                if i >= args.len() {
                    return Err(String::from("--denoiser requires 'off', 'vad_only', or 'vad_and_asr'"));
                }
                denoiser_override = Some(DenoiserScope::parse(&args[i]));
            }
            "--asr-mode" => {
                i += 1;
                if i >= args.len() {
                    return Err(String::from("--asr-mode requires 'dual', 'zipformer', or 'sensevoice'"));
                }
                asr_mode = Some(AsrMode::parse(&args[i]));
            }
            "--simulate-speaking" => {
                simulate_speaking = true;
            }
            "--pstn" => {
                is_pstn = true;
            }
            "--turn-detector" => {
                i += 1;
                if i >= args.len() {
                    return Err(String::from("--turn-detector requires a base URL (e.g. http://127.0.0.1:18202)"));
                }
                turn_detector_url = Some(args[i].clone());
            }
            "--last-assistant" => {
                i += 1;
                if i >= args.len() {
                    return Err(String::from("--last-assistant requires assistant context text"));
                }
                last_assistant_text = Some(args[i].clone());
            }
            "--json" => {
                json = true;
            }
            other => {
                return Err(format!("unknown argument '{}'", other));
            }
        }
        i += 1;
    }

    if let Some(wav_path) = replay_wav {
        return Ok(RunMode::Replay(ReplayCliArgs {
            wav_path,
            compare,
            vad_override,
            denoiser_override,
            asr_mode,
            simulate_speaking,
            is_pstn,
            turn_detector_url,
            last_assistant_text,
            json,
        }));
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

    let mut pipeline = TurnAsrPipeline::from_parts(
        AsrMode::Dual,
        Box::new(EnergyAcousticVad::default()),
        None,
        None,
    );
    if !pipeline.push_frame(&frame_16k, 20).is_speech {
        return Err("TurnAsrPipeline VAD self-check failed".to_string());
    }

    let cfg = TurnConfig::default();
    let mut ctrl = BargeInController::new(cfg);
    ctrl.start_speaking();
    if ctrl.on_frame(20, true, false) != (BargeInAction::SoftPause { fade_out_ms: 30 }) {
        return Err("barge-in SoftPause self-check failed".to_string());
    }
    ctrl.start_speaking();
    if ctrl.on_frame(20, false, false) != BargeInAction::ResumePlayback {
        return Err("barge-in ResumePlayback self-check failed".to_string());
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

    let pb = PlaybackBuffer::new();
    pb.push_pcm24k(&frame_24k);
    let mut out_24k = vec![0i16; DEFAULT_FRAME_SAMPLES_24K];
    if !pb.pop_frame_20ms(&mut out_24k) || pb.pending_samples() != 0 {
        return Err("PlaybackBuffer self-check failed".to_string());
    }

    Ok(())
}

struct LoadedSpeechComponents {
    default_mode: AsrMode,
    silero_vad: Option<Arc<SileroVadFactory>>,
    ten_vad: Option<Arc<SileroVadFactory>>,
    gtcrn_denoiser: Option<Arc<GtcrnDenoiserFactory>>,
    streaming_asr: Option<Arc<dyn StreamingAsrEngine>>,
    offline_asr: Option<Arc<dyn OfflineAsrEngine>>,
}

fn load_speech_components(load_both_vads: bool, quiet: bool) -> LoadedSpeechComponents {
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
            return LoadedSpeechComponents {
                default_mode,
                silero_vad: None,
                ten_vad: None,
                gtcrn_denoiser: None,
                streaming_asr: None,
                offline_asr: None,
            };
        }
    };

    let selected_vad = VadEngineKind::parse(
        &env::var("VOICE_VAD_BACKEND").unwrap_or_else(|_| "silero".to_string()),
    );

    // 1a. Silero VAD v5
    let silero_path = env::var("SILERO_VAD_MODEL_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(&home).join("local-asr/models/silero-vad/silero_vad.onnx"));
    let silero_vad = if (load_both_vads || selected_vad == VadEngineKind::SileroV5)
        && silero_path.is_file()
    {
        match SileroVadFactory::new(runtime.clone(), SileroVadConfig::new(silero_path.clone())) {
            Ok(f) => {
                if !quiet {
                    println!(
                        "agent-react voice-media loaded Silero VAD v5 from {}",
                        silero_path.display()
                    );
                }
                Some(Arc::new(f))
            }
            Err(err) => {
                eprintln!("[voice-media] Silero VAD v5 load failed: {}", err);
                None
            }
        }
    } else {
        if !quiet && selected_vad == VadEngineKind::SileroV5 {
            eprintln!(
                "[voice-media] Silero VAD v5 model not found ({}), using EnergyAcousticVad",
                silero_path.display()
            );
        }
        None
    };

    // 1b. TEN-VAD (optional A/B backend)
    let ten_path = env::var("TEN_VAD_MODEL_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(&home).join("local-asr/models/ten-vad/ten-vad.onnx"));
    let ten_vad = if (load_both_vads || selected_vad == VadEngineKind::TenVad) && ten_path.is_file() {
        match SileroVadFactory::new(
            runtime.clone(),
            SileroVadConfig::new_ten_vad(ten_path.clone()),
        ) {
            Ok(f) => {
                if !quiet {
                    println!(
                        "agent-react voice-media loaded TEN-VAD from {}",
                        ten_path.display()
                    );
                }
                Some(Arc::new(f))
            }
            Err(err) => {
                eprintln!("[voice-media] TEN-VAD load failed: {}", err);
                None
            }
        }
    } else {
        if !quiet && selected_vad == VadEngineKind::TenVad {
            eprintln!(
                "[voice-media] TEN-VAD model not found ({}), falling back",
                ten_path.display()
            );
        }
        None
    };

    // 1c. Optional GTCRN online speech denoiser (16kHz CPU ONNX)
    let gtcrn_path = env::var("GTCRN_MODEL_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(&home).join("local-asr/models/gtcrn/gtcrn_simple.onnx"));
    let gtcrn_denoiser = if gtcrn_path.is_file() {
        match GtcrnDenoiserFactory::new(runtime.clone(), GtcrnDenoiserConfig::new(gtcrn_path.clone()))
        {
            Ok(f) => {
                if !quiet {
                    println!(
                        "agent-react voice-media loaded GTCRN online denoiser from {} (frame_shift={})",
                        gtcrn_path.display(),
                        f.frame_shift()
                    );
                }
                Some(Arc::new(f))
            }
            Err(err) => {
                eprintln!("[voice-media] GTCRN online denoiser load failed: {}", err);
                None
            }
        }
    } else {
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
                if !quiet {
                    println!(
                        "agent-react voice-media loaded Streaming ASR ({}) from {}",
                        rec.name(),
                        streaming_asr_dir.display()
                    );
                }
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
    let sensevoice_lang = env::var("SENSEVOICE_LANGUAGE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "zh".to_string());
    let offline_asr: Option<Arc<dyn OfflineAsrEngine>> = if sensevoice_dir.is_dir() {
        match SenseVoiceOfflineAsr::load(runtime.clone(), &sensevoice_dir, 4, &sensevoice_lang, true) {
            Ok(rec) => {
                if !quiet {
                    println!(
                        "agent-react voice-media loaded SenseVoiceSmall (lang={}) from {}",
                        sensevoice_lang,
                        sensevoice_dir.display()
                    );
                }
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

    LoadedSpeechComponents {
        default_mode,
        silero_vad,
        ten_vad,
        gtcrn_denoiser,
        streaming_asr,
        offline_asr,
    }
}

fn init_asr_pipeline_factory() -> AsrPipelineFactory {
    let selected_vad = VadEngineKind::parse(
        &env::var("VOICE_VAD_BACKEND").unwrap_or_else(|_| "silero".to_string()),
    );
    let denoiser_scope = DenoiserScope::parse(
        &env::var("VOICE_DENOISER_SCOPE").unwrap_or_else(|_| "off".to_string()),
    );
    let comps = load_speech_components(selected_vad == VadEngineKind::TenVad, false);
    let vad_factory = match selected_vad {
        VadEngineKind::TenVad => comps.ten_vad.or(comps.silero_vad),
        VadEngineKind::SileroV5 => comps.silero_vad,
    };
    AsrPipelineFactory::new(
        comps.default_mode,
        vad_factory,
        comps.streaming_asr,
        comps.offline_asr,
    )
    .with_denoiser(comps.gtcrn_denoiser, denoiser_scope)
}

fn print_replay_reports(reports: &[ReplayReport], json_output: bool) {
    if json_output {
        if let Ok(s) = serde_json::to_string_pretty(reports) {
            println!("{}", s);
        }
        return;
    }
    println!(
        "{:<28} {:<13} {:<17} {:>6} {:>7} {:>5} {:>5} {:>5} {:>5} {:>5}",
        "VARIANT", "VAD", "DENOISER", "RTF", "SPEECH%", "SOFT", "HARD", "SWAL", "UTTS", "WALL"
    );
    println!("{}", "-".repeat(104));
    for r in reports {
        println!(
            "{:<28} {:<13} {:<17} {:>6.3} {:>6.1}% {:>5} {:>5} {:>5} {:>5} {:>4}ms",
            r.label,
            r.vad,
            r.denoiser,
            r.rtf,
            r.speech_ratio * 100.0,
            r.soft_pause_count,
            r.hard_cancel_count,
            r.backchannel_swallowed_count,
            r.utterances.len(),
            r.wall_time_ms,
        );
    }
    for r in reports {
        if !r.utterances.is_empty() {
            println!("\n[{}] utterances ({}):", r.label, r.utterances.len());
            for u in &r.utterances {
                println!(
                    "  @{}ms [{} speech={}ms sv={:?}ms pred={:?}/{:?} swallowed={}] {:?}",
                    u.at_ms,
                    u.engine,
                    u.speech_ms,
                    u.sensevoice_ms,
                    u.turn_pred_prob,
                    u.turn_pred_decision,
                    u.swallowed_as_backchannel,
                    u.text
                );
            }
        }
    }
}

async fn handle_http_connection(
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
struct TranscribeRequest {
    #[serde(default)]
    pcm_16k_base64: String,
    #[serde(default)]
    audio_base64: String,
}

fn decode_base64_bytes(input: &str) -> Result<Vec<u8>, String> {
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

fn decode_pcm16le_16k(raw: &[u8]) -> Result<Vec<i16>, String> {
    // Strip standard 44-byte RIFF/WAVE header if caller uploaded a WAV container.
    let pcm_bytes = if raw.len() > 44 && &raw[0..4] == b"RIFF" && &raw[8..12] == b"WAVE" {
        &raw[44..]
    } else {
        raw
    };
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

async fn handle_asr_transcribe(engine: &VoiceEngine, body: &[u8]) -> (&'static str, String) {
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
        RunMode::Replay(replay_args) => {
            let wav = match load_wav_file_16k(&replay_args.wav_path) {
                Ok(w) => w,
                Err(err) => {
                    eprintln!("agent-react voice-media replay error: {}", err);
                    std::process::exit(1);
                }
            };
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");

            rt.block_on(async move {
                let comps = load_speech_components(
                    replay_args.compare || replay_args.vad_override == Some(VadEngineKind::TenVad),
                    replay_args.json,
                );
                let td_url = replay_args.turn_detector_url.clone().or_else(|| {
                    env::var("TURN_DETECTOR_URL")
                        .ok()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                });
                let td_client = td_url.map(|u| DualTurnDetectorClient::new(reqwest::Client::new(), Some(u)));

                let opts = ReplayOptions {
                    asr_mode: replay_args.asr_mode,
                    is_pstn: replay_args.is_pstn,
                    simulate_speaking: replay_args.simulate_speaking,
                    last_assistant_text: replay_args.last_assistant_text.clone(),
                    trailing_silence_ms: 800,
                };

                let mut variants: Vec<(String, AsrPipelineFactory)> = Vec::new();
                if replay_args.compare {
                    let mut vads: Vec<Option<Arc<SileroVadFactory>>> = Vec::new();
                    if let Some(ref s) = comps.silero_vad {
                        vads.push(Some(s.clone()));
                    }
                    if let Some(ref t) = comps.ten_vad {
                        vads.push(Some(t.clone()));
                    }
                    if vads.is_empty() {
                        vads.push(None);
                    }
                    let mut scopes = vec![DenoiserScope::Off];
                    if comps.gtcrn_denoiser.is_some() {
                        scopes.push(DenoiserScope::VadOnly);
                        scopes.push(DenoiserScope::VadAndAsr);
                    }
                    for vad in vads {
                        for &scope in &scopes {
                            let factory = AsrPipelineFactory::new(
                                comps.default_mode,
                                vad.clone(),
                                comps.streaming_asr.clone(),
                                comps.offline_asr.clone(),
                            )
                            .with_denoiser(comps.gtcrn_denoiser.clone(), scope);
                            let label = format!("{}+{}", factory.vad_name(), scope.as_str());
                            variants.push((label, factory));
                        }
                    }
                } else {
                    let selected_vad = replay_args.vad_override.unwrap_or_else(|| {
                        VadEngineKind::parse(
                            &env::var("VOICE_VAD_BACKEND").unwrap_or_else(|_| "silero".to_string()),
                        )
                    });
                    let selected_scope = replay_args.denoiser_override.unwrap_or_else(|| {
                        DenoiserScope::parse(
                            &env::var("VOICE_DENOISER_SCOPE").unwrap_or_else(|_| "off".to_string()),
                        )
                    });
                    let vad_factory = match selected_vad {
                        VadEngineKind::TenVad => comps.ten_vad.or(comps.silero_vad),
                        VadEngineKind::SileroV5 => comps.silero_vad,
                    };
                    let factory = AsrPipelineFactory::new(
                        comps.default_mode,
                        vad_factory,
                        comps.streaming_asr,
                        comps.offline_asr,
                    )
                    .with_denoiser(comps.gtcrn_denoiser, selected_scope);
                    let label = format!("{}+{}", factory.vad_name(), factory.denoiser_name());
                    variants.push((label, factory));
                }

                let mut reports = Vec::with_capacity(variants.len());
                for (label, factory) in variants {
                    let report = run_offline_replay(
                        label,
                        &wav,
                        &factory,
                        td_client.as_ref(),
                        &opts,
                    )
                    .await;
                    reports.push(report);
                }
                print_replay_reports(&reports, replay_args.json);
            });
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
#[path = "main_tests.rs"]
mod tests;
