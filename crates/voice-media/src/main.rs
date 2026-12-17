mod bootstrap;
mod cli;
mod http_server;

use std::env;
use std::sync::Arc;

use tokio::net::TcpListener;

use voice_media::asr_pipeline::AsrPipelineFactory;
use voice_media::audio::{DEFAULT_PREROLL_MS, OUTPUT_SAMPLE_RATE_HZ};
use voice_media::denoiser::DenoiserScope;
use voice_media::replay::{load_wav_file_16k, run_offline_replay, ReplayOptions};
use voice_media::rtc::{VoiceEngine, VoiceEngineConfig};
use voice_media::turn::TurnConfig;
use voice_media::turn_detector::DualTurnDetectorClient;
use voice_media::vad_silero::{SileroVadFactory, VadEngineKind};

#[cfg(test)]
use std::path::PathBuf;
#[cfg(test)]
use voice_media::signaling::{SignalingPayload, VoiceSignalingEvent};

use bootstrap::{init_asr_pipeline_factory, load_speech_components, run_startup_self_check};
use cli::{parse_cli_args, print_replay_reports, RunMode};
#[cfg(test)]
use cli::ReplayCliArgs;
use http_server::serve_on_listener;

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
