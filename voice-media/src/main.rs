use std::env;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

use voice_media::audio::{
    compute_rms, resample_16k_to_24k, FadeEnvelope, RingAudioBuffer, DEFAULT_FRAME_SAMPLES_16K,
    DEFAULT_FRAME_SAMPLES_24K, DEFAULT_PREROLL_MS, OUTPUT_SAMPLE_RATE_HZ,
};
use voice_media::livekit_bridge::{AudioFramePump, LiveKitRoomConfig};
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
                    return Err(String::from("--bind requires an address (e.g. 127.0.0.1:19890)"));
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
    // 1. Audio DSP check: 280ms pre-roll ring buffer, RMS, 16k->24k resample, 30ms fade envelope.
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

    // 2. VAD + Semantic Turn Boundary tracker check.
    let mut tracker = TurnBoundaryTracker::new(
        TurnBoundaryConfig::default(),
        EnergyAcousticVad::default(),
        HeuristicSemanticTurnDetector,
    );
    if tracker.process_frame(&frame_16k, 20, "你好。") != TurnBoundaryEvent::Speaking {
        return Err("VAD boundary tracker self-check failed".to_string());
    }

    // 3. Two-stage barge-in state machine check.
    let cfg = TurnConfig::default();
    let mut ctrl = BargeInController::new(cfg);
    ctrl.start_speaking();
    if ctrl.on_frame(20, true, false) != (BargeInAction::SoftPause { fade_out_ms: 30 }) {
        return Err("barge-in SoftPause self-check failed".to_string());
    }

    // 4. LiveKit DataChannel JSON signaling round-trip check.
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

    // 5. LiveKit bridge config & 24kHz audio frame pump check.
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

fn handle_http_connection(mut stream: TcpStream) -> Result<(), String> {
    let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    let mut req_line = String::new();
    let n = reader.read_line(&mut req_line).map_err(|e| e.to_string())?;
    if n == 0 {
        return Ok(());
    }

    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("/");
    let path = raw_path.split('?').next().unwrap_or("/");

    let mut content_len: usize = 0;
    loop {
        let mut line = String::new();
        let read_len = reader.read_line(&mut line).map_err(|e| e.to_string())?;
        if read_len == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            content_len = rest.trim().parse::<usize>().unwrap_or(0);
        }
    }

    let mut body = vec![0u8; content_len.min(1024 * 1024)];
    if !body.is_empty() {
        reader.read_exact(&mut body).map_err(|e| e.to_string())?;
    }

    let (status_line, resp_body) = match (method, path) {
        ("GET", "/health") | ("GET", "/healthz") => (
            "HTTP/1.1 200 OK",
            format!(
                "{{\"status\":\"ok\",\"service\":\"voice-media\",\"output_sample_rate\":{},\"preroll_ms\":{}}}",
                OUTPUT_SAMPLE_RATE_HZ, DEFAULT_PREROLL_MS
            ),
        ),
        ("GET", "/readyz") => match run_startup_self_check() {
            Ok(()) => (
                "HTTP/1.1 200 OK",
                format!(
                    "{{\"status\":\"ready\",\"service\":\"voice-media\",\"output_sample_rate\":{}}}",
                    OUTPUT_SAMPLE_RATE_HZ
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
    stream
        .write_all(response.as_bytes())
        .map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())?;
    Ok(())
}

fn serve_on_listener(listener: TcpListener, max_requests: Option<usize>) -> Result<usize, String> {
    let mut handled: usize = 0;
    for incoming in listener.incoming() {
        let stream = incoming.map_err(|e| e.to_string())?;
        handle_http_connection(stream)?;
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
            let listener = match TcpListener::bind(&bind_addr) {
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
                "agent-react voice-media listening on {} (preroll={}ms, out={}Hz)",
                local, DEFAULT_PREROLL_MS, OUTPUT_SAMPLE_RATE_HZ
            );
            if let Err(err) = serve_on_listener(listener, max_requests) {
                eprintln!("agent-react voice-media serve error: {}", err);
                std::process::exit(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    fn send_raw_http(addr: std::net::SocketAddr, request: &str) -> String {
        let mut sock = TcpStream::connect(addr).unwrap();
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
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || serve_on_listener(listener, Some(4)).unwrap());

        // 1. GET /healthz
        let r_health = send_raw_http(addr, "GET /healthz HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(r_health.starts_with("HTTP/1.1 200 OK"));
        assert!(r_health.contains("\"service\":\"voice-media\""));
        assert!(r_health.contains("\"output_sample_rate\":24000"));

        // 2. GET /readyz
        let r_ready = send_raw_http(addr, "GET /readyz HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(r_ready.starts_with("HTTP/1.1 200 OK"));
        assert!(r_ready.contains("\"status\":\"ready\""));

        // 3. POST /v1/signaling/validate (valid)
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

        // 4. POST /v1/signaling/validate (invalid JSON)
        let bad = "{not-json";
        let req_bad = format!(
            "POST /v1/signaling/validate HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            bad.len(),
            bad
        );
        let r_bad = send_raw_http(addr, &req_bad);
        assert!(r_bad.starts_with("HTTP/1.1 400 Bad Request"));

        let handled = server.join().unwrap();
        assert_eq!(handled, 4);
    }
}
