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

    let replay = parse_cli_args(&[
        String::from("voice-media"),
        String::from("--replay"),
        String::from("/tmp/sample.wav"),
        String::from("--compare"),
        String::from("--simulate-speaking"),
        String::from("--pstn"),
        String::from("--vad"),
        String::from("ten-vad"),
        String::from("--denoiser"),
        String::from("vad_only"),
        String::from("--last-assistant"),
        String::from("请问您的手机号是多少？"),
        String::from("--json"),
    ])
    .unwrap();
    assert_eq!(
        replay,
        RunMode::Replay(ReplayCliArgs {
            wav_path: PathBuf::from("/tmp/sample.wav"),
            compare: true,
            vad_override: Some(VadEngineKind::TenVad),
            denoiser_override: Some(DenoiserScope::VadOnly),
            asr_mode: None,
            simulate_speaking: true,
            is_pstn: true,
            turn_detector_url: None,
            last_assistant_text: Some(String::from("请问您的手机号是多少？")),
            json: true,
        })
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
