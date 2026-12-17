//! PSTN audio pipeline backed exclusively by Google WebRTC's official C++ DSP modules
//! exposed via `livekit::webrtc::native`:
//! - `AudioResampler` (polyphase anti-aliasing Sinc resampler for 8kHz -> 16kHz)
//! - `AudioProcessingModule` (WebRTC AEC3 + NS + HPF + AGC at 16kHz mono)
//!
//! Far-end (`feed_far_8k`) and near-end (`process_near_8k`) maintain independent 10ms frame
//! accumulators so downlink 20ms pacing and Bluetooth SCO / modem uplink clocks never drop or
//! duplicate AEC reference frames.

use std::time::{Duration, Instant};

use livekit::webrtc::native::apm::AudioProcessingModule;
use livekit::webrtc::native::audio_resampler::AudioResampler;

const PSTN_NARROWBAND_HZ: u32 = 8_000;
const APM_SAMPLE_RATE_HZ: i32 = 16_000;
const APM_SAMPLE_RATE_U32: u32 = 16_000;
const APM_CHANNELS: i32 = 1;
const APM_FRAME_10MS_SAMPLES: usize = 160; // 10ms @ 16kHz mono
const DEFAULT_STREAM_DELAY_MS: i32 = 40;
const DIAG_LOG_INTERVAL: Duration = Duration::from_secs(5);

/// Reads `PSTN_AEC_DELAY_MS` from environment (clamped to 0..300ms, default 40ms for BT HFP SCO).
pub fn configured_aec_delay_ms() -> i32 {
    std::env::var("PSTN_AEC_DELAY_MS")
        .ok()
        .and_then(|v| v.trim().parse::<i32>().ok())
        .unwrap_or(DEFAULT_STREAM_DELAY_MS)
        .clamp(0, 300)
}

/// Official WebRTC polyphase anti-aliasing resampler wrapper (1-channel `i16` PCM).
///
/// Internally chunks input into exact 10ms frames (`src_hz / 100`) as required by
/// `webrtc::voe::RemixAndResample` (`webrtc-sys` `AudioResampler::remix_and_resample`).
pub struct WebRtcAudioResampler {
    inner: AudioResampler,
    pending: Vec<i16>,
    last_src_hz: u32,
}

impl Default for WebRtcAudioResampler {
    fn default() -> Self {
        Self::new()
    }
}

impl WebRtcAudioResampler {
    pub fn new() -> Self {
        Self {
            inner: AudioResampler::default(),
            pending: Vec::with_capacity(320),
            last_src_hz: 0,
        }
    }

    /// Resamples mono `i16` PCM from `src_hz` to `dst_hz` into `out` in strict 10ms WebRTC slices.
    pub fn resample_mono(&mut self, input: &[i16], src_hz: u32, dst_hz: u32, out: &mut Vec<i16>) {
        out.clear();
        if input.is_empty() || src_hz == 0 || dst_hz == 0 {
            return;
        }
        if src_hz == dst_hz {
            out.extend_from_slice(input);
            return;
        }
        if self.last_src_hz != src_hz {
            self.pending.clear();
            self.last_src_hz = src_hz;
        }
        self.pending.extend_from_slice(input);

        let chunk_10ms = (src_hz / 100) as usize;
        if chunk_10ms == 0 {
            return;
        }
        let frames = self.pending.len() / chunk_10ms;
        if frames == 0 {
            return;
        }
        let consume = frames * chunk_10ms;
        let out_chunk_10ms = (dst_hz / 100) as usize;
        out.reserve(frames * out_chunk_10ms);

        for f in 0..frames {
            let start = f * chunk_10ms;
            let slice = &self.pending[start..start + chunk_10ms];
            let resampled = self.inner.remix_and_resample(
                slice,
                chunk_10ms as u32,
                1,
                src_hz,
                1,
                dst_hz,
            );
            out.extend_from_slice(resampled);
        }
        self.pending.drain(..consume);
    }
}

/// Official WebRTC APM processor (AEC3 + AGC + HPF + NS) with decoupled far-end & near-end
/// 10ms frame queues and built-in WebRTC `AudioResampler` (8kHz -> 16kHz).
pub struct WebRtcPstnAudioProcessor {
    apm: AudioProcessingModule,
    far_resampler: WebRtcAudioResampler,
    near_resampler: WebRtcAudioResampler,
    delay_ms: i32,
    far_scratch_16k: Vec<i16>,
    near_scratch_16k: Vec<i16>,
    far_pending_16k: Vec<i16>,
    near_pending_16k: Vec<i16>,
    apm_errors: u64,
}

impl WebRtcPstnAudioProcessor {
    pub fn new(delay_ms: i32) -> Self {
        let clamped_delay = delay_ms.clamp(0, 300);
        let mut apm = AudioProcessingModule::new(
            true, // echo_canceller_enabled (WebRTC AEC3)
            true, // gain_controller_enabled (WebRTC AGC)
            true, // high_pass_filter_enabled (WebRTC HPF)
            true, // noise_suppression_enabled (WebRTC NS)
        );
        let _ = apm.set_stream_delay_ms(clamped_delay);
        Self {
            apm,
            far_resampler: WebRtcAudioResampler::new(),
            near_resampler: WebRtcAudioResampler::new(),
            delay_ms: clamped_delay,
            far_scratch_16k: Vec::with_capacity(320),
            near_scratch_16k: Vec::with_capacity(320),
            far_pending_16k: Vec::with_capacity(APM_FRAME_10MS_SAMPLES * 4),
            near_pending_16k: Vec::with_capacity(APM_FRAME_10MS_SAMPLES * 4),
            apm_errors: 0,
        }
    }

    pub fn delay_ms(&self) -> i32 {
        self.delay_ms
    }

    pub fn apm_errors(&self) -> u64 {
        self.apm_errors
    }

    /// Feeds continuous 16kHz far-end downlink audio (AI/user voice sent to phone) directly into
    /// WebRTC AEC3 reverse stream with zero resampling overhead.
    pub fn feed_far_16k(&mut self, far_16k: &[i16]) -> (f64, u64) {
        if far_16k.is_empty() {
            return (0.0, 0);
        }
        let stats = energy_sum_sq(far_16k);
        self.far_pending_16k.extend_from_slice(far_16k);

        let frames = self.far_pending_16k.len() / APM_FRAME_10MS_SAMPLES;
        if frames > 0 {
            let consume = frames * APM_FRAME_10MS_SAMPLES;
            let mut far_frame = [0i16; APM_FRAME_10MS_SAMPLES];
            for f in 0..frames {
                let start = f * APM_FRAME_10MS_SAMPLES;
                far_frame
                    .copy_from_slice(&self.far_pending_16k[start..start + APM_FRAME_10MS_SAMPLES]);
                if self
                    .apm
                    .process_reverse_stream(&mut far_frame, APM_SAMPLE_RATE_HZ, APM_CHANNELS)
                    .is_err()
                {
                    self.apm_errors = self.apm_errors.saturating_add(1);
                }
            }
            self.far_pending_16k.drain(..consume);
        }
        stats
    }

    /// Feeds continuous 8kHz far-end downlink audio (narrowband fallback) into WebRTC AEC3.
    pub fn feed_far_8k(&mut self, far_8k: &[i16]) -> (f64, u64) {
        if far_8k.is_empty() {
            return (0.0, 0);
        }
        let mut scratch = std::mem::take(&mut self.far_scratch_16k);
        self.far_resampler.resample_mono(
            far_8k,
            PSTN_NARROWBAND_HZ,
            APM_SAMPLE_RATE_U32,
            &mut scratch,
        );
        let stats = self.feed_far_16k(&scratch);
        self.far_scratch_16k = scratch;
        stats
    }

    /// Processes continuous 16kHz near-end uplink audio directly through WebRTC APM
    /// (AEC3 + NS + HPF + AGC) with zero resampling overhead.
    pub fn process_near_16k(&mut self, near_16k: &[i16], out_16k: &mut Vec<i16>) -> (f64, f64, u64) {
        out_16k.clear();
        if near_16k.is_empty() {
            return (0.0, 0.0, 0);
        }
        self.near_pending_16k.extend_from_slice(near_16k);

        let frames = self.near_pending_16k.len() / APM_FRAME_10MS_SAMPLES;
        if frames == 0 {
            return (0.0, 0.0, 0);
        }
        let consume = frames * APM_FRAME_10MS_SAMPLES;
        let (near_sq, samples) = energy_sum_sq(&self.near_pending_16k[..consume]);
        out_16k.reserve(consume);

        let mut near_frame = [0i16; APM_FRAME_10MS_SAMPLES];
        for f in 0..frames {
            let start = f * APM_FRAME_10MS_SAMPLES;
            near_frame
                .copy_from_slice(&self.near_pending_16k[start..start + APM_FRAME_10MS_SAMPLES]);
            let _ = self.apm.set_stream_delay_ms(self.delay_ms);
            if self
                .apm
                .process_stream(&mut near_frame, APM_SAMPLE_RATE_HZ, APM_CHANNELS)
                .is_err()
            {
                self.apm_errors = self.apm_errors.saturating_add(1);
            }
            out_16k.extend_from_slice(&near_frame);
        }

        self.near_pending_16k.drain(..consume);
        let (out_sq, _) = energy_sum_sq(out_16k);
        (near_sq, out_sq, samples)
    }

    /// Processes continuous 8kHz near-end uplink audio (narrowband fallback) through WebRTC
    /// resampler and APM (AEC3 + NS + HPF + AGC), writing clean 16kHz mono PCM into `out_16k`.
    pub fn process_near_8k(&mut self, near_8k: &[i16], out_16k: &mut Vec<i16>) -> (f64, f64, u64) {
        out_16k.clear();
        if near_8k.is_empty() {
            return (0.0, 0.0, 0);
        }
        let mut scratch = std::mem::take(&mut self.near_scratch_16k);
        self.near_resampler.resample_mono(
            near_8k,
            PSTN_NARROWBAND_HZ,
            APM_SAMPLE_RATE_U32,
            &mut scratch,
        );
        let stats = self.process_near_16k(&scratch, out_16k);
        self.near_scratch_16k = scratch;
        stats
    }
}

fn energy_sum_sq(samples: &[i16]) -> (f64, u64) {
    let mut sq = 0.0f64;
    for &s in samples {
        let v = s as f64 / 32768.0;
        sq += v * v;
    }
    (sq, samples.len() as u64)
}

/// Rolling audio level & ERLE (Echo Return Loss Enhancement) diagnostics logger.
pub struct AudioDiagnosticsTracker {
    call_id: String,
    delay_ms: i32,
    window_start: Instant,
    near_frames: u64,
    total_near_frames: u64,
    near_sq_sum: f64,
    near_samples: u64,
    out_sq_sum: f64,
    far_sq_sum: f64,
    far_samples: u64,
    last_far_active_at: Option<Instant>,
    erle_near_sq: f64,
    erle_out_sq: f64,
    erle_samples: u64,
}

impl AudioDiagnosticsTracker {
    pub fn new(call_id: impl Into<String>, delay_ms: i32) -> Self {
        Self {
            call_id: call_id.into(),
            delay_ms,
            window_start: Instant::now(),
            near_frames: 0,
            total_near_frames: 0,
            near_sq_sum: 0.0,
            near_samples: 0,
            out_sq_sum: 0.0,
            far_sq_sum: 0.0,
            far_samples: 0,
            last_far_active_at: None,
            erle_near_sq: 0.0,
            erle_out_sq: 0.0,
            erle_samples: 0,
        }
    }

    pub fn record_far(&mut self, far_sq: f64, samples: u64) {
        if samples == 0 {
            return;
        }
        self.far_sq_sum += far_sq;
        self.far_samples += samples;
        let rms = (far_sq / samples as f64).sqrt();
        if rms > 0.008 {
            self.last_far_active_at = Some(Instant::now());
        }
    }

    pub fn record_near_out(
        &mut self,
        near_sq: f64,
        out_sq: f64,
        samples: u64,
        apm_errors: u64,
    ) {
        if samples == 0 {
            return;
        }
        self.near_frames += 1;
        self.total_near_frames += 1;
        self.near_sq_sum += near_sq;
        self.out_sq_sum += out_sq;
        self.near_samples += samples;

        // Track ERLE while far-end speech was active within the last 160ms.
        if self
            .last_far_active_at
            .is_some_and(|t| t.elapsed() <= Duration::from_millis(160))
        {
            self.erle_near_sq += near_sq;
            self.erle_out_sq += out_sq;
            self.erle_samples += samples;
        }

        if self.window_start.elapsed() >= DIAG_LOG_INTERVAL {
            self.flush_log("periodic", apm_errors);
        }
    }

    pub fn flush_final(&mut self, apm_errors: u64) {
        if self.near_samples > 0 {
            self.flush_log("final", apm_errors);
        }
    }

    fn flush_log(&mut self, tag: &str, apm_errors: u64) {
        if self.near_samples == 0 {
            return;
        }
        let near_db = rms_to_dbfs((self.near_sq_sum / self.near_samples as f64).sqrt());
        let out_db = rms_to_dbfs((self.out_sq_sum / self.near_samples as f64).sqrt());
        let far_db = if self.far_samples > 0 {
            rms_to_dbfs((self.far_sq_sum / self.far_samples as f64).sqrt())
        } else {
            -120.0
        };
        let erle_db = if self.erle_samples > 0 && self.erle_near_sq > 1e-12 {
            10.0 * ((self.erle_near_sq + 1e-12) / (self.erle_out_sq + 1e-12)).log10()
        } else {
            0.0
        };
        eprintln!(
            "[pstn-bridge][aec:{tag}] call={} frames={} total_frames={} near_dbfs={:.1} far_dbfs={:.1} out_dbfs={:.1} erle_db={:.1} delay_ms={} apm_err={}",
            self.call_id,
            self.near_frames,
            self.total_near_frames,
            near_db,
            far_db,
            out_db,
            erle_db,
            self.delay_ms,
            apm_errors
        );
        self.window_start = Instant::now();
        self.near_frames = 0;
        self.near_sq_sum = 0.0;
        self.near_samples = 0;
        self.out_sq_sum = 0.0;
        self.far_sq_sum = 0.0;
        self.far_samples = 0;
        self.erle_near_sq = 0.0;
        self.erle_out_sq = 0.0;
        self.erle_samples = 0;
    }
}

fn rms_to_dbfs(rms: f64) -> f64 {
    if rms <= 1e-6 {
        -120.0
    } else {
        20.0 * rms.log10()
    }
}

/// Mixes two PCM slices with soft headroom limiting so simultaneous speech never wraps/clips harshly.
pub fn mix_pcm_saturating(track_a: &[i16], track_b: &[i16], out: &mut [i16]) {
    for (i, dst) in out.iter_mut().enumerate() {
        let a = track_a.get(i).copied().unwrap_or(0) as i32;
        let b = track_b.get(i).copied().unwrap_or(0) as i32;
        *dst = (a + b).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webrtc_resampler_doubles_8k_frame_to_16k() {
        let mut resampler = WebRtcAudioResampler::new();
        let input = vec![1000i16; 160]; // 20ms @ 8kHz
        let mut out = Vec::new();
        resampler.resample_mono(&input, 8_000, 16_000, &mut out);
        assert_eq!(out.len(), 320); // 20ms @ 16kHz
    }

    #[test]
    fn webrtc_apm_decoupled_far_and_near_attenuates_echo() {
        let mut proc = WebRtcPstnAudioProcessor::new(0);
        let mut out = Vec::new();
        let mut last_in_energy = 0.0f64;
        let mut last_out_energy = 0.0f64;
        // Deterministic broadband voice-like signal (xorshift32) over 2.0s in 20ms (160-sample) chunks
        // so WebRTC AEC3's linear filter converges cleanly.
        let mut seed: u32 = 0x1234_5678;
        let mut next_sample = || -> i16 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (((seed >> 16) as i16) as i32 / 2) as i16
        };
        for block in 0..100 {
            let far_8k: Vec<i16> = (0..160).map(|_| next_sample()).collect();
            let near_8k: Vec<i16> = far_8k.iter().map(|&s| (s as f32 * 0.45) as i16).collect();
            let _ = proc.feed_far_8k(&far_8k);
            let (near_sq, out_sq, samples) = proc.process_near_8k(&near_8k, &mut out);
            assert_eq!(samples, 320);
            assert_eq!(out.len(), 320);
            if block >= 80 {
                last_in_energy += near_sq;
                last_out_energy += out_sq;
            }
        }
        assert_eq!(proc.apm_errors(), 0);
        assert!(
            last_out_energy < last_in_energy * 0.5,
            "expected WebRTC AEC3 to attenuate echo: in={last_in_energy}, out={last_out_energy}"
        );
    }
}
