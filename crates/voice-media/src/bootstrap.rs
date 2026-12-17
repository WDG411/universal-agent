//! Startup self-check and ONNX speech component initialization (`Silero/TEN-VAD`, `GTCRN`, `Paraformer`, `SenseVoice`).

use std::env;
use std::path::PathBuf;
use std::sync::Arc;

use voice_media::asr_pipeline::{AsrMode, AsrPipelineFactory, TurnAsrPipeline};
use voice_media::asr_sensevoice::{OfflineAsrEngine, SenseVoiceOfflineAsr};
use voice_media::asr_streaming::{SherpaStreamingAsr, StreamingAsrEngine};
use voice_media::audio::{
    compute_rms, resample_16k_to_24k, FadeEnvelope, RingAudioBuffer, DEFAULT_FRAME_SAMPLES_16K,
    DEFAULT_FRAME_SAMPLES_24K, OUTPUT_SAMPLE_RATE_HZ,
};
use voice_media::denoiser::{DenoiserScope, GtcrnDenoiserConfig, GtcrnDenoiserFactory};
use voice_media::playback::PlaybackBuffer;
use voice_media::sherpa_ffi::SherpaRuntime;
use voice_media::signaling::{SignalingPayload, VoiceSignalingEvent};
use voice_media::turn::{BargeInAction, BargeInController, TurnConfig};
use voice_media::vad::EnergyAcousticVad;
use voice_media::vad_silero::{SileroVadConfig, SileroVadFactory, VadEngineKind};

pub(crate) fn run_startup_self_check() -> Result<(), String> {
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

pub(crate) struct LoadedSpeechComponents {
    pub(crate) default_mode: AsrMode,
    pub(crate) silero_vad: Option<Arc<SileroVadFactory>>,
    pub(crate) ten_vad: Option<Arc<SileroVadFactory>>,
    pub(crate) gtcrn_denoiser: Option<Arc<GtcrnDenoiserFactory>>,
    pub(crate) streaming_asr: Option<Arc<dyn StreamingAsrEngine>>,
    pub(crate) offline_asr: Option<Arc<dyn OfflineAsrEngine>>,
}

pub(crate) fn load_speech_components(load_both_vads: bool, quiet: bool) -> LoadedSpeechComponents {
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

pub(crate) fn init_asr_pipeline_factory() -> AsrPipelineFactory {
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

