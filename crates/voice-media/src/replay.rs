//! Lightweight offline WAV replay & A/B benchmark engine for `voice-media`.
//!
//! Feeds 16-bit PCM WAV recordings (auto-downmixing stereo and resampling to 16kHz)
//! frame-by-frame (20ms / 320 samples) through the real `TurnAsrPipeline`,
//! `BargeInController`, and optional `DualTurnDetectorClient` so VAD (`silero` vs `ten-vad`),
//! GTCRN denoiser (`off` vs `vad_only` vs `vad_and_asr`), and turn-taking thresholds can be
//! A/B-compared quantitatively in seconds before touching production.

use std::fs;
use std::path::Path;
use std::time::Instant;

use serde::Serialize;

use crate::asr_pipeline::{AsrMode, AsrPipelineFactory};
use crate::audio::{
    resample_linear_into, DEFAULT_FRAME_MS, DEFAULT_FRAME_SAMPLES_16K, INPUT_SAMPLE_RATE_HZ,
};
use crate::turn::{
    should_swallow_backchannel_final, BargeInAction, BargeInController, TurnConfig,
};
use crate::turn_detector::{
    map_turn_prob_to_silence_decision, DualTurnDetectorClient, TurnSilenceDecision,
    MAX_TURN_AUDIO_SAMPLES_16K,
};

/// Parsed WAV waveform normalized to 16kHz mono `i16` PCM.
#[derive(Debug, Clone)]
pub struct LoadedWav16k {
    pub original_sample_rate: u32,
    pub original_channels: u16,
    pub samples_16k: Vec<i16>,
}

impl LoadedWav16k {
    pub fn duration_ms(&self) -> u64 {
        (self.samples_16k.len() as u64 * 1000) / INPUT_SAMPLE_RATE_HZ as u64
    }
}

/// Parses an uncompressed 16-bit PCM RIFF/WAV byte slice into 16kHz mono `i16` samples.
pub fn decode_wav_bytes_to_16k_mono(bytes: &[u8]) -> Result<LoadedWav16k, String> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("invalid WAV header (expected RIFF/WAVE)".to_string());
    }

    let mut pos = 12usize;
    let mut audio_format: Option<u16> = None;
    let mut channels: Option<u16> = None;
    let mut sample_rate: Option<u32> = None;
    let mut bits_per_sample: Option<u16> = None;
    let mut data_slice: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let chunk_id = &bytes[pos..pos + 4];
        let chunk_size =
            u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]])
                as usize;
        pos += 8;
        let end = pos.saturating_add(chunk_size).min(bytes.len());
        let chunk_data = &bytes[pos..end];

        if chunk_id == b"fmt " && chunk_data.len() >= 16 {
            audio_format = Some(u16::from_le_bytes([chunk_data[0], chunk_data[1]]));
            channels = Some(u16::from_le_bytes([chunk_data[2], chunk_data[3]]));
            sample_rate = Some(u32::from_le_bytes([
                chunk_data[4],
                chunk_data[5],
                chunk_data[6],
                chunk_data[7],
            ]));
            bits_per_sample = Some(u16::from_le_bytes([chunk_data[14], chunk_data[15]]));
        } else if chunk_id == b"data" {
            data_slice = Some(chunk_data);
            break;
        }

        // RIFF chunks are word-aligned (padded to even length).
        pos = end + (chunk_size % 2);
    }

    let fmt = audio_format.ok_or_else(|| "WAV missing fmt chunk".to_string())?;
    if fmt != 1 {
        return Err(format!("unsupported WAV audio format {} (only PCM=1 supported)", fmt));
    }
    let ch = channels.ok_or_else(|| "WAV missing channel count".to_string())?;
    if ch == 0 || ch > 2 {
        return Err(format!("unsupported WAV channel count {} (expected 1 or 2)", ch));
    }
    let sr = sample_rate.ok_or_else(|| "WAV missing sample rate".to_string())?;
    if sr < 8_000 || sr > 96_000 {
        return Err(format!("unsupported WAV sample rate {}Hz", sr));
    }
    let bps = bits_per_sample.ok_or_else(|| "WAV missing bits_per_sample".to_string())?;
    if bps != 16 {
        return Err(format!("unsupported WAV bit depth {} (only 16-bit PCM supported)", bps));
    }
    let raw = data_slice.ok_or_else(|| "WAV missing data chunk".to_string())?;

    let frame_bytes = (ch as usize) * 2;
    let frame_count = raw.len() / frame_bytes;
    let mut mono = Vec::with_capacity(frame_count);
    for frame in raw.chunks_exact(frame_bytes) {
        if ch == 1 {
            mono.push(i16::from_le_bytes([frame[0], frame[1]]));
        } else {
            let l = i16::from_le_bytes([frame[0], frame[1]]) as i32;
            let r = i16::from_le_bytes([frame[2], frame[3]]) as i32;
            mono.push(((l + r) / 2) as i16);
        }
    }

    let samples_16k = if sr == INPUT_SAMPLE_RATE_HZ {
        mono
    } else {
        let mut resampled = Vec::new();
        resample_linear_into(&mono, sr, INPUT_SAMPLE_RATE_HZ, &mut resampled);
        resampled
    };

    Ok(LoadedWav16k {
        original_sample_rate: sr,
        original_channels: ch,
        samples_16k,
    })
}

/// Loads a WAV file from disk into 16kHz mono PCM.
pub fn load_wav_file_16k(path: &Path) -> Result<LoadedWav16k, String> {
    let bytes =
        fs::read(path).map_err(|e| format!("failed to read WAV {}: {}", path.display(), e))?;
    decode_wav_bytes_to_16k_mono(&bytes)
}

/// Encodes 16kHz mono `i16` PCM samples into standard RIFF/WAV bytes (useful for tests/fixtures).
pub fn encode_wav_16k_mono(samples: &[i16]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let riff_len = 36 + data_len;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM = 1
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&INPUT_SAMPLE_RATE_HZ.to_le_bytes());
    out.extend_from_slice(&(INPUT_SAMPLE_RATE_HZ * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// Options controlling one offline WAV replay pass.
#[derive(Debug, Clone)]
pub struct ReplayOptions {
    pub asr_mode: Option<AsrMode>,
    pub is_pstn: bool,
    /// When true, simulates the assistant continuously speaking during the replay
    /// to quantify false barge-in (`soft_pause`, `hard_cancel`, `backchannel_swallowed`).
    pub simulate_speaking: bool,
    pub last_assistant_text: Option<String>,
    /// Optional trailing silence (ms) appended after the WAV so final utterances flush naturally.
    pub trailing_silence_ms: u32,
}

impl Default for ReplayOptions {
    fn default() -> Self {
        Self {
            asr_mode: None,
            is_pstn: false,
            simulate_speaking: false,
            last_assistant_text: None,
            trailing_silence_ms: 800,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayUtteranceEvent {
    pub at_ms: u64,
    pub text: String,
    pub engine: String,
    pub speech_ms: u32,
    pub sensevoice_ms: Option<u32>,
    pub swallowed_as_backchannel: bool,
    pub turn_pred_prob: Option<f32>,
    pub turn_pred_decision: Option<String>,
}

/// Quantitative summary produced by replaying one WAV through a `(VAD, Denoiser, ASR)` config.
#[derive(Debug, Clone, Serialize)]
pub struct ReplayReport {
    pub label: String,
    pub vad: String,
    pub denoiser: String,
    pub asr_mode: String,
    pub audio_duration_ms: u64,
    pub wall_time_ms: u64,
    pub rtf: f64,
    pub total_frames: usize,
    pub speech_frames: usize,
    pub speech_ratio: f64,
    pub soft_pause_count: u32,
    pub hard_cancel_count: u32,
    pub resume_count: u32,
    pub backchannel_swallowed_count: u32,
    pub turn_predict_calls: u32,
    pub early_commit_count: u32,
    pub utterances: Vec<ReplayUtteranceEvent>,
}

/// Runs a deterministic frame-by-frame offline replay over `wav` using the real
/// `TurnAsrPipeline`, `BargeInController`, and optional `DualTurnDetectorClient`.
pub async fn run_offline_replay(
    label: impl Into<String>,
    wav: &LoadedWav16k,
    factory: &AsrPipelineFactory,
    turn_detector: Option<&DualTurnDetectorClient>,
    opts: &ReplayOptions,
) -> ReplayReport {
    let mut pipeline = factory.create_session(opts.asr_mode);
    pipeline.set_silence_ceiling_ms(520);
    pipeline.set_allow_short_backchannels(opts.is_pstn);

    let mut barge_in = BargeInController::new(TurnConfig::default());
    let mut simulated_speaking = opts.simulate_speaking;
    let mut simulated_soft_paused = false;
    let mut rearm_after_silence = false;

    let mut samples = wav.samples_16k.clone();
    let pad_samples = ((opts.trailing_silence_ms as usize) * INPUT_SAMPLE_RATE_HZ as usize) / 1000;
    if pad_samples > 0 {
        samples.resize(samples.len() + pad_samples, 0);
    }

    let mut total_frames = 0usize;
    let mut speech_frames = 0usize;
    let mut backchannel_swallowed_count = 0u32;
    let mut turn_predict_calls = 0u32;
    let mut early_commit_count = 0u32;
    let mut turn_check_fired = false;
    let mut last_pred_prob: Option<f32> = None;
    let mut last_pred_decision: Option<String> = None;
    let mut utterances = Vec::new();

    let t0 = Instant::now();
    let mut offset = 0usize;
    while offset < samples.len() {
        let end = (offset + DEFAULT_FRAME_SAMPLES_16K).min(samples.len());
        let mut frame_buf = [0i16; DEFAULT_FRAME_SAMPLES_16K];
        let len = end - offset;
        frame_buf[..len].copy_from_slice(&samples[offset..end]);
        offset = end;

        total_frames += 1;
        let at_ms = (total_frames as u64) * (DEFAULT_FRAME_MS as u64);
        let res = pipeline.push_frame(&frame_buf, DEFAULT_FRAME_MS);
        if res.is_speech {
            speech_frames += 1;
        }

        let partial = if pipeline.in_speech() {
            let cur = pipeline.current_partial().trim();
            if !cur.is_empty() {
                Some(cur.to_string())
            } else {
                res.partial
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
            }
        } else {
            None
        };

        if opts.simulate_speaking {
            if rearm_after_silence && !res.is_speech && !pipeline.in_speech() {
                rearm_after_silence = false;
                simulated_speaking = true;
            }
            if simulated_speaking {
                barge_in.start_speaking();
            } else if !simulated_soft_paused {
                barge_in.finish_speaking();
            }
            match barge_in.on_frame_with_partial(DEFAULT_FRAME_MS, res.is_speech, partial.as_deref())
            {
                BargeInAction::SoftPause { .. } => {
                    simulated_soft_paused = true;
                }
                BargeInAction::ResumePlayback => {
                    simulated_soft_paused = false;
                    simulated_speaking = true;
                }
                BargeInAction::HardCancel => {
                    simulated_soft_paused = false;
                    // Wait for the current speech/noise burst to finish before re-arming
                    // simulated speaking so one continuous utterance counts as one barge-in.
                    simulated_speaking = false;
                    rearm_after_silence = true;
                }
                BargeInAction::None => {}
            }
        }

        let mut committed_utt = res.final_utterance;

        if res.is_speech {
            turn_check_fired = false;
            last_pred_prob = None;
            last_pred_decision = None;
            pipeline.set_silence_ceiling_ms(520);
        } else if committed_utt.is_some() {
            turn_check_fired = false;
            pipeline.set_silence_ceiling_ms(520);
        } else if let Some(det) = turn_detector {
            if pipeline.in_speech()
                && pipeline.speech_ms() >= 120
                && pipeline.silence_ms() >= 200
                && !turn_check_fired
            {
                turn_check_fired = true;
                turn_predict_calls += 1;
                let partial_str = pipeline.current_partial().to_string();
                let pcm_slice = pipeline.recent_pcm_16k(MAX_TURN_AUDIO_SAMPLES_16K).to_vec();
                let pred = det
                    .predict_with_context(
                        &partial_str,
                        &pcm_slice,
                        pipeline.silence_ms(),
                        opts.last_assistant_text.as_deref(),
                    )
                    .await;
                last_pred_prob = Some(pred.probability);
                match map_turn_prob_to_silence_decision(pred.probability, opts.is_pstn) {
                    TurnSilenceDecision::CommitNow => {
                        last_pred_decision = Some("commit_now".to_string());
                        early_commit_count += 1;
                        committed_utt = pipeline.commit_now();
                        turn_check_fired = false;
                        pipeline.set_silence_ceiling_ms(520);
                    }
                    TurnSilenceDecision::HoldCeilingMs(ms) => {
                        last_pred_decision = Some(format!("hold_{}ms", ms));
                        pipeline.set_silence_ceiling_ms(ms);
                    }
                }
            }
        }

        if let Some(utt) = committed_utt {
            let playback_active = opts.simulate_speaking && (simulated_speaking || simulated_soft_paused);
            let swallowed = should_swallow_backchannel_final(&utt.text, playback_active);
            if swallowed {
                backchannel_swallowed_count += 1;
                if simulated_soft_paused {
                    barge_in.force_resume();
                    simulated_soft_paused = false;
                }
            }
            utterances.push(ReplayUtteranceEvent {
                at_ms,
                text: utt.text,
                engine: utt.engine,
                speech_ms: utt.speech_ms,
                sensevoice_ms: utt.sensevoice_ms,
                swallowed_as_backchannel: swallowed,
                turn_pred_prob: last_pred_prob.take(),
                turn_pred_decision: last_pred_decision.take(),
            });
        }
    }

    let wall_time_ms = t0.elapsed().as_millis() as u64;
    let audio_duration_ms = wav.duration_ms();
    let rtf = if audio_duration_ms > 0 {
        (wall_time_ms as f64) / (audio_duration_ms as f64)
    } else {
        0.0
    };
    let speech_ratio = if total_frames > 0 {
        (speech_frames as f64) / (total_frames as f64)
    } else {
        0.0
    };

    ReplayReport {
        label: label.into(),
        vad: factory.vad_name().to_string(),
        denoiser: factory.denoiser_name().to_string(),
        asr_mode: pipeline.mode().as_str().to_string(),
        audio_duration_ms,
        wall_time_ms,
        rtf: (rtf * 10_000.0).round() / 10_000.0,
        total_frames,
        speech_frames,
        speech_ratio: (speech_ratio * 10_000.0).round() / 10_000.0,
        soft_pause_count: barge_in.soft_pause_count(),
        hard_cancel_count: barge_in.hard_cancel_count(),
        resume_count: barge_in.resume_count(),
        backchannel_swallowed_count,
        turn_predict_calls,
        early_commit_count,
        utterances,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_encode_and_decode_roundtrip_16k_mono() {
        let pcm: Vec<i16> = (0..1600)
            .map(|i| ((i as f32 * 0.1).sin() * 12_000.0) as i16)
            .collect();
        let wav_bytes = encode_wav_16k_mono(&pcm);
        let decoded = decode_wav_bytes_to_16k_mono(&wav_bytes).expect("decode wav");
        assert_eq!(decoded.original_sample_rate, 16_000);
        assert_eq!(decoded.original_channels, 1);
        assert_eq!(decoded.samples_16k, pcm);
        assert_eq!(decoded.duration_ms(), 100);
    }

    #[tokio::test]
    async fn offline_replay_tracks_speech_ratio_and_barge_in_counts_on_synthetic_wav() {
        // 200ms silence + 300ms loud tone + 300ms silence
        let mut samples = vec![0i16; 3_200];
        samples.extend(vec![10_000i16; 4_800]);
        samples.extend(vec![0i16; 4_800]);
        let wav = LoadedWav16k {
            original_sample_rate: 16_000,
            original_channels: 1,
            samples_16k: samples,
        };
        let factory = AsrPipelineFactory::empty();
        let opts = ReplayOptions {
            simulate_speaking: true,
            trailing_silence_ms: 0,
            ..Default::default()
        };
        let report = run_offline_replay("synthetic", &wav, &factory, None, &opts).await;
        assert_eq!(report.vad, "energy-vad");
        assert_eq!(report.denoiser, "off");
        assert_eq!(report.audio_duration_ms, 800);
        assert!(report.speech_frames >= 12, "expected speech frames >= 12, got {}", report.speech_frames);
        assert_eq!(report.soft_pause_count, 1);
        assert_eq!(report.hard_cancel_count, 1);
    }
}
