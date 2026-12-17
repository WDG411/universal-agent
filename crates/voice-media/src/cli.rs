//! Command-line parsing and offline WAV replay report formatting for `voice-media`.

use std::env;
use std::path::PathBuf;

use voice_media::asr_pipeline::AsrMode;
use voice_media::denoiser::DenoiserScope;
use voice_media::replay::ReplayReport;
use voice_media::vad_silero::VadEngineKind;

pub(crate) const DEFAULT_SERVE_BIND: &str = "127.0.0.1:19890";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReplayCliArgs {
    pub(crate) wav_path: PathBuf,
    pub(crate) compare: bool,
    pub(crate) vad_override: Option<VadEngineKind>,
    pub(crate) denoiser_override: Option<DenoiserScope>,
    pub(crate) asr_mode: Option<AsrMode>,
    pub(crate) simulate_speaking: bool,
    pub(crate) is_pstn: bool,
    pub(crate) turn_detector_url: Option<String>,
    pub(crate) last_assistant_text: Option<String>,
    pub(crate) json: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RunMode {
    Check,
    Serve {
        bind_addr: String,
        max_requests: Option<usize>,
    },
    Replay(ReplayCliArgs),
}

pub(crate) fn parse_cli_args(args: &[String]) -> Result<RunMode, String> {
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


pub(crate) fn print_replay_reports(reports: &[ReplayReport], json_output: bool) {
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

