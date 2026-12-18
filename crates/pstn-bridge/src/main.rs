//! `pstn-bridge` daemon entry point (`--check` self-test & `--serve` loopback daemon).

use std::env;
use std::sync::Arc;

use pstn_bridge::audio_dsp::{WebRtcAudioResampler, WebRtcPstnAudioProcessor};
use pstn_bridge::bridge_session::BridgeCallManager;
use pstn_bridge::driver::hfp_at::HfpCallTracker;
use pstn_bridge::driver::mock::MockPstnDriver;
use pstn_bridge::driver::{normalize_phone_number, PstnDriver};
use pstn_bridge::http_api::{build_router, HttpApiState};

fn run_self_check() -> Result<(), String> {
    if normalize_phone_number("+86 138-0013-8000")? != "+8613800138000" {
        return Err("phone normalization check failed".to_string());
    }
    let mut resampler = WebRtcAudioResampler::new();
    let frame_8k = vec![2000i16; 160];
    let mut pcm_16k = Vec::new();
    resampler.resample_mono(&frame_8k, 8_000, 16_000, &mut pcm_16k);
    if pcm_16k.len() != 320 {
        return Err("WebRTC AudioResampler 8k->16k length check failed".to_string());
    }

    let mut apm = WebRtcPstnAudioProcessor::new(40);
    let _ = apm.feed_far_8k(&vec![0i16; 160]);
    let (_, _, samples) = apm.process_near_8k(&frame_8k, &mut pcm_16k);
    if samples != 320 || pcm_16k.len() != 320 || apm.apm_errors() != 0 {
        return Err("WebRTC APM self-check failed".to_string());
    }

    let mut tracker = HfpCallTracker::default();
    tracker.apply_cind_test(r#"+CIND: ("call",(0,1)),("callsetup",(0-3))"#);
    if tracker.map.call_idx != Some(1) || tracker.map.callsetup_idx != Some(2) {
        return Err("HFP +CIND parser self-check failed".to_string());
    }

    #[cfg(target_os = "linux")]
    {
        use pstn_bridge::driver::msbc::{MsbcCodec, MSBC_FRAME_SAMPLES};
        let mut msbc = MsbcCodec::new()?;
        let pcm: Vec<i16> = (0..MSBC_FRAME_SAMPLES)
            .map(|i| (((i as f32) * 0.25).sin() * 8000.0) as i16)
            .collect();
        let pkt = msbc.encode_h2_packet(&pcm)?;
        let mut decoded = Vec::new();
        msbc.push_rx_bytes(&pkt, &mut decoded);
        if decoded.len() != MSBC_FRAME_SAMPLES {
            return Err("mSBC libsbc decode self-check failed".to_string());
        }
        let mut plc_out = Vec::new();
        msbc.conceal_lost_frame(&mut plc_out);
        if plc_out.len() != MSBC_FRAME_SAMPLES {
            return Err("spandsp PLC self-check failed".to_string());
        }
    }
    Ok(())
}

async fn resolve_driver() -> Arc<dyn PstnDriver> {
    let requested = env::var("PSTN_DRIVER")
        .unwrap_or_else(|_| "bluez_hfp".to_string())
        .trim()
        .to_ascii_lowercase();
    let alias = env::var("PSTN_BT_ALIAS").unwrap_or_else(|_| "Universal-Agent-G15".to_string());

    if requested == "mock" {
        eprintln!("[pstn-bridge] starting with MockPstnDriver");
        return Arc::new(MockPstnDriver::new());
    }

    #[cfg(target_os = "linux")]
    if requested == "bluez_hfp" || requested == "auto" {
        match pstn_bridge::driver::bluez_hfp::BluezHfpDriver::init(&alias).await {
            Ok(drv) => {
                eprintln!("[pstn-bridge] BluezHfpDriver initialized (alias={})", alias);
                return Arc::new(drv);
            }
            Err(err) => {
                let allow_mock_fallback = env::var("PSTN_ALLOW_MOCK_FALLBACK")
                    .map(|v| v == "true" || v == "1")
                    .unwrap_or(false)
                    && !env::var("PSTN_DRIVER_STRICT")
                        .map(|v| v == "true" || v == "1")
                        .unwrap_or(false);
                if allow_mock_fallback {
                    eprintln!(
                        "[pstn-bridge] WARN: BluezHfpDriver init failed ({}); PSTN_ALLOW_MOCK_FALLBACK=true -> using MockPstnDriver",
                        err
                    );
                    return Arc::new(MockPstnDriver::new());
                }
                eprintln!(
                    "[pstn-bridge] FATAL: BluezHfpDriver init failed ({}); refusing silent mock fallback",
                    err
                );
                std::process::exit(1);
            }
        }
    }

    eprintln!(
        "[pstn-bridge] FATAL: unsupported PSTN_DRIVER='{}' on this platform (set PSTN_DRIVER=mock explicitly for simulation)",
        requested
    );
    std::process::exit(1);
}

fn resolve_bind_addr(env_val: Option<String>) -> String {
    env_val
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "127.0.0.1:18203".to_string())
}

fn format_bind_failure(bind_addr: &str, err: &dyn std::fmt::Display) -> String {
    format!("PSTN_BRIDGE_BIND_FAILED ({}): {}", bind_addr, err)
}

fn format_serve_failure(err: &dyn std::fmt::Display) -> String {
    format!("PSTN_BRIDGE_SERVE_FAILED: {}", err)
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = env::args().collect();
    if args.iter().any(|a| a == "--check") {
        if let Err(err) = run_self_check() {
            eprintln!("PSTN_BRIDGE_CHECK_FAILED: {}", err);
            std::process::exit(1);
        }
        println!("PSTN_BRIDGE_CHECK_OK");
        return;
    }

    if let Err(err) = run_self_check() {
        eprintln!("PSTN_BRIDGE_STARTUP_SELF_CHECK_FAILED: {}", err);
        std::process::exit(1);
    }

    let bind_addr = resolve_bind_addr(env::var("PSTN_BRIDGE_BIND").ok());
    let gateway_url =
        env::var("GATEWAY_BASE_URL").unwrap_or_else(|_| "http://127.0.0.1:18000".to_string());
    let internal_secret = env::var("APP_SECRET_KEY").unwrap_or_default();

    let driver = resolve_driver().await;
    let manager = BridgeCallManager::new(driver, gateway_url, internal_secret.clone());
    let router = build_router(HttpApiState {
        manager,
        internal_secret: Arc::new(internal_secret),
    });

    let listener = match tokio::net::TcpListener::bind(&bind_addr).await {
        Ok(l) => l,
        Err(err) => {
            eprintln!("{}", format_bind_failure(&bind_addr, &err));
            std::process::exit(1);
        }
    };
    eprintln!("[pstn-bridge] listening on http://{}", bind_addr);
    if let Err(err) = axum::serve(listener, router).await {
        eprintln!("{}", format_serve_failure(&err));
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_bind_addr_defaults_and_trims_overrides() {
        assert_eq!(resolve_bind_addr(None), "127.0.0.1:18203");
        assert_eq!(resolve_bind_addr(Some("   ".to_string())), "127.0.0.1:18203");
        assert_eq!(
            resolve_bind_addr(Some(" 127.0.0.1:19000 \n".to_string())),
            "127.0.0.1:19000"
        );
    }

    #[test]
    fn startup_failure_messages_include_structured_prefix_and_context() {
        let bind_msg = format_bind_failure("127.0.0.1:18203", &"address in use");
        assert_eq!(
            bind_msg,
            "PSTN_BRIDGE_BIND_FAILED (127.0.0.1:18203): address in use"
        );
        let serve_msg = format_serve_failure(&"listener closed");
        assert_eq!(serve_msg, "PSTN_BRIDGE_SERVE_FAILED: listener closed");
    }
}
