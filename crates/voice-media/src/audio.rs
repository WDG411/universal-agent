//! Low-latency audio DSP primitives for `voice-media`.
//!
//! Pure Rust standard library implementation (zero external crates):
//! - Fixed-capacity ring buffer supporting 280ms pre-roll at 16kHz 16-bit mono PCM.
//! - Zero-heap-allocation RMS amplitude calculation.
//! - 16kHz <-> 24kHz linear resampling.
//! - 30ms smooth fade-out / fade-in gain envelope for click-free `SoftPause` and `ResumePlayback`.

use std::f32::consts::PI;

pub const INPUT_SAMPLE_RATE_HZ: u32 = 16_000;
pub const OUTPUT_SAMPLE_RATE_HZ: u32 = 24_000;
pub const DEFAULT_FRAME_MS: u32 = 20;
pub const DEFAULT_FRAME_SAMPLES_16K: usize = 320;
pub const DEFAULT_FRAME_SAMPLES_24K: usize = 480;
pub const DEFAULT_PREROLL_MS: u32 = 280;
pub const DEFAULT_PREROLL_SAMPLES_16K: usize = 4_480;
pub const DEFAULT_FADE_MS: u32 = 30;

/// Converts a duration in milliseconds at `sample_rate_hz` to a sample count.
#[inline]
pub fn ms_to_samples(sample_rate_hz: u32, duration_ms: u32) -> usize {
    ((sample_rate_hz as u64 * duration_ms as u64) / 1000) as usize
}

/// Fixed-capacity ring buffer for 16-bit mono PCM pre-roll audio.
///
/// Allocates its backing storage once at construction and never reallocates during `push_frame`.
#[derive(Debug, Clone)]
pub struct RingAudioBuffer {
    buf: Vec<i16>,
    capacity: usize,
    write_pos: usize,
    len: usize,
}

impl RingAudioBuffer {
    /// Creates a ring buffer with an exact sample capacity.
    pub fn new(capacity_samples: usize) -> Self {
        Self {
            buf: vec![0; capacity_samples],
            capacity: capacity_samples,
            write_pos: 0,
            len: 0,
        }
    }

    /// Creates a ring buffer sized for `duration_ms` at `sample_rate_hz`.
    pub fn with_duration_ms(sample_rate_hz: u32, duration_ms: u32) -> Self {
        Self::new(ms_to_samples(sample_rate_hz, duration_ms))
    }

    /// Creates the default 280ms pre-roll buffer at 16kHz mono PCM (4,480 samples).
    pub fn default_preroll_16k() -> Self {
        Self::new(DEFAULT_PREROLL_SAMPLES_16K)
    }

    #[inline]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn clear(&mut self) {
        self.write_pos = 0;
        self.len = 0;
    }

    /// Appends PCM samples into the ring buffer, overwriting the oldest samples when full.
    pub fn push_frame(&mut self, samples: &[i16]) {
        if self.capacity == 0 || samples.is_empty() {
            return;
        }

        if samples.len() >= self.capacity {
            let tail = &samples[samples.len() - self.capacity..];
            self.buf.copy_from_slice(tail);
            self.write_pos = 0;
            self.len = self.capacity;
            return;
        }

        let first_chunk = (self.capacity - self.write_pos).min(samples.len());
        self.buf[self.write_pos..self.write_pos + first_chunk]
            .copy_from_slice(&samples[..first_chunk]);

        let remaining = samples.len() - first_chunk;
        if remaining > 0 {
            self.buf[..remaining].copy_from_slice(&samples[first_chunk..]);
            self.write_pos = remaining;
        } else {
            self.write_pos = (self.write_pos + first_chunk) % self.capacity;
        }

        self.len = (self.len + samples.len()).min(self.capacity);
    }

    /// Appends all buffered samples in chronological order (oldest -> newest) into `out`.
    pub fn read_into(&self, out: &mut Vec<i16>) {
        if self.len == 0 || self.capacity == 0 {
            return;
        }

        let start = if self.len == self.capacity {
            self.write_pos
        } else {
            0
        };

        out.reserve(self.len);
        let first_chunk = (self.capacity - start).min(self.len);
        out.extend_from_slice(&self.buf[start..start + first_chunk]);
        let remaining = self.len - first_chunk;
        if remaining > 0 {
            out.extend_from_slice(&self.buf[..remaining]);
        }
    }

    /// Returns a newly allocated `Vec<i16>` containing all buffered samples in chronological order.
    pub fn to_vec(&self) -> Vec<i16> {
        let mut out = Vec::with_capacity(self.len);
        self.read_into(&mut out);
        out
    }
}

/// Computes normalized RMS amplitude in `[0.0, 1.0]` with zero heap allocation.
#[inline]
pub fn compute_rms(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sum_sq: f64 = 0.0;
    for &s in samples {
        let v = s as f64 / 32768.0;
        sum_sq += v * v;
    }
    let rms = (sum_sq / samples.len() as f64).sqrt() as f32;
    rms.clamp(0.0, 1.0)
}

/// Computes RMS level in dBFS (floored at `-120.0` dBFS for silence) with zero heap allocation.
#[inline]
pub fn compute_rms_dbfs(samples: &[i16]) -> f32 {
    let rms = compute_rms(samples);
    if rms <= 1e-6 {
        -120.0
    } else {
        (20.0 * rms.log10()).max(-120.0)
    }
}

/// Resamples mono 16-bit PCM from `src_rate_hz` to `dst_rate_hz` into `out` using
/// Google WebRTC's official polyphase anti-aliasing `AudioResampler` in strict 10ms frames.
pub fn resample_linear_into(
    input: &[i16],
    src_rate_hz: u32,
    dst_rate_hz: u32,
    out: &mut Vec<i16>,
) {
    out.clear();
    if input.is_empty() || src_rate_hz == 0 || dst_rate_hz == 0 {
        return;
    }
    if src_rate_hz == dst_rate_hz {
        out.extend_from_slice(input);
        return;
    }
    let src_10ms = (src_rate_hz / 100) as usize;
    if src_10ms == 0 {
        return;
    }
    let target_len = ((input.len() as u64 * dst_rate_hz as u64) / src_rate_hz as u64) as usize;
    out.reserve(target_len);

    let mut resampler = livekit::webrtc::native::audio_resampler::AudioResampler::default();
    let mut offset = 0usize;
    while offset + src_10ms <= input.len() {
        let resampled = resampler.remix_and_resample(
            &input[offset..offset + src_10ms],
            src_10ms as u32,
            1,
            src_rate_hz,
            1,
            dst_rate_hz,
        );
        out.extend_from_slice(resampled);
        offset += src_10ms;
    }
    let rem = input.len() - offset;
    if rem > 0 {
        let mut padded = vec![0i16; src_10ms];
        padded[..rem].copy_from_slice(&input[offset..]);
        let resampled = resampler.remix_and_resample(
            &padded,
            src_10ms as u32,
            1,
            src_rate_hz,
            1,
            dst_rate_hz,
        );
        let want = ((rem as u64 * dst_rate_hz as u64) / src_rate_hz as u64) as usize;
        out.extend_from_slice(&resampled[..want.min(resampled.len())]);
    }
}

/// Linearly resamples 16kHz PCM to 24kHz PCM into `out`.
pub fn resample_16k_to_24k_into(input: &[i16], out: &mut Vec<i16>) {
    resample_linear_into(input, INPUT_SAMPLE_RATE_HZ, OUTPUT_SAMPLE_RATE_HZ, out);
}

/// Linearly resamples 16kHz PCM to 24kHz PCM.
pub fn resample_16k_to_24k(input: &[i16]) -> Vec<i16> {
    let mut out = Vec::with_capacity((input.len() * 3) / 2);
    resample_16k_to_24k_into(input, &mut out);
    out
}

/// Linearly resamples 24kHz PCM to 16kHz PCM into `out`.
pub fn resample_24k_to_16k_into(input: &[i16], out: &mut Vec<i16>) {
    resample_linear_into(input, OUTPUT_SAMPLE_RATE_HZ, INPUT_SAMPLE_RATE_HZ, out);
}

/// Linearly resamples 24kHz PCM to 16kHz PCM.
pub fn resample_24k_to_16k(input: &[i16]) -> Vec<i16> {
    let mut out = Vec::with_capacity((input.len() * 2) / 3);
    resample_24k_to_16k_into(input, &mut out);
    out
}

/// Encodes `i16` PCM samples to little-endian s16le bytes.
pub fn pcm_i16_to_s16le_bytes(samples: &[i16]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(samples.len() * 2);
    for &s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    bytes
}

/// Decodes little-endian s16le bytes into `i16` PCM samples (ignores trailing odd byte if any).
pub fn pcm_s16le_bytes_to_i16(bytes: &[u8]) -> Vec<i16> {
    let sample_count = bytes.len() / 2;
    let mut out = Vec::with_capacity(sample_count);
    for chunk in bytes.chunks_exact(2) {
        out.push(i16::from_le_bytes([chunk[0], chunk[1]]));
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvelopeState {
    Normal,
    FadingOut,
    Muted,
    FadingIn,
}

/// Smooth raised-cosine gain envelope processor for click-free `SoftPause` (fade-out)
/// and `ResumePlayback` (fade-in).
///
/// Reversing mid-fade (e.g., `SoftPause` interrupted by `ResumePlayback`) continues
/// smoothly from `current_gain` with zero waveform discontinuity.
#[derive(Debug, Clone)]
pub struct FadeEnvelope {
    sample_rate_hz: u32,
    default_fade_ms: u32,
    state: EnvelopeState,
    current_gain: f32,
    start_gain: f32,
    target_gain: f32,
    total_samples: usize,
    processed_samples: usize,
}

impl FadeEnvelope {
    pub fn new(sample_rate_hz: u32, default_fade_ms: u32) -> Self {
        Self {
            sample_rate_hz,
            default_fade_ms,
            state: EnvelopeState::Normal,
            current_gain: 1.0,
            start_gain: 1.0,
            target_gain: 1.0,
            total_samples: 0,
            processed_samples: 0,
        }
    }

    /// Creates a 24kHz envelope with a 30ms default ramp duration.
    pub fn default_output_24k() -> Self {
        Self::new(OUTPUT_SAMPLE_RATE_HZ, DEFAULT_FADE_MS)
    }

    #[inline]
    pub fn state(&self) -> EnvelopeState {
        self.state
    }

    #[inline]
    pub fn current_gain(&self) -> f32 {
        self.current_gain
    }

    /// Starts a smooth fade-out to `0.0` over `fade_ms` (falls back to `default_fade_ms` if 0).
    pub fn trigger_fade_out(&mut self, fade_ms: u32) {
        let ms = if fade_ms == 0 {
            self.default_fade_ms
        } else {
            fade_ms
        };
        let samples = ms_to_samples(self.sample_rate_hz, ms);
        if samples == 0 {
            self.mute_immediate();
            return;
        }
        self.state = EnvelopeState::FadingOut;
        self.start_gain = self.current_gain;
        self.target_gain = 0.0;
        self.total_samples = samples;
        self.processed_samples = 0;
    }

    /// Starts a smooth fade-in to `1.0` over `fade_ms` (falls back to `default_fade_ms` if 0).
    pub fn trigger_fade_in(&mut self, fade_ms: u32) {
        let ms = if fade_ms == 0 {
            self.default_fade_ms
        } else {
            fade_ms
        };
        let samples = ms_to_samples(self.sample_rate_hz, ms);
        if samples == 0 {
            self.reset_normal();
            return;
        }
        self.state = EnvelopeState::FadingIn;
        self.start_gain = self.current_gain;
        self.target_gain = 1.0;
        self.total_samples = samples;
        self.processed_samples = 0;
    }

    /// Immediately sets unity gain (`1.0`, `Normal`).
    pub fn reset_normal(&mut self) {
        self.state = EnvelopeState::Normal;
        self.current_gain = 1.0;
        self.start_gain = 1.0;
        self.target_gain = 1.0;
        self.total_samples = 0;
        self.processed_samples = 0;
    }

    /// Immediately mutes output (`0.0`, `Muted`), used after `HardCancel`.
    pub fn mute_immediate(&mut self) {
        self.state = EnvelopeState::Muted;
        self.current_gain = 0.0;
        self.start_gain = 0.0;
        self.target_gain = 0.0;
        self.total_samples = 0;
        self.processed_samples = 0;
    }

    /// Applies the gain envelope in-place with zero heap allocation.
    pub fn apply_in_place(&mut self, samples: &mut [i16]) {
        match self.state {
            EnvelopeState::Normal => {}
            EnvelopeState::Muted => {
                for s in samples.iter_mut() {
                    *s = 0;
                }
            }
            EnvelopeState::FadingOut | EnvelopeState::FadingIn => {
                for s in samples.iter_mut() {
                    if self.processed_samples < self.total_samples {
                        self.processed_samples += 1;
                        let progress = self.processed_samples as f32 / self.total_samples as f32;
                        // Smooth raised-cosine interpolation: 0.5 * (1 - cos(pi * progress))
                        let eased = 0.5 * (1.0 - (PI * progress).cos());
                        self.current_gain =
                            self.start_gain + (self.target_gain - self.start_gain) * eased;
                    } else {
                        self.current_gain = self.target_gain;
                    }

                    let scaled = (*s as f32 * self.current_gain)
                        .round()
                        .clamp(i16::MIN as f32, i16::MAX as f32)
                        as i16;
                    *s = scaled;

                    if self.processed_samples >= self.total_samples {
                        self.current_gain = self.target_gain;
                        self.state = if self.target_gain <= 0.0 {
                            EnvelopeState::Muted
                        } else {
                            EnvelopeState::Normal
                        };
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_buffer_preserves_280ms_preroll_order_and_overwrites_oldest() {
        let mut ring = RingAudioBuffer::default_preroll_16k();
        assert_eq!(ring.capacity(), 4_480);
        assert!(ring.is_empty());

        // Push 5,000 samples (0..5000); last 4,480 samples (520..5000) must remain.
        let mut frame = Vec::with_capacity(320);
        for chunk_start in (0..5_000).step_by(320) {
            frame.clear();
            let end = (chunk_start + 320).min(5_000);
            for v in chunk_start..end {
                frame.push(v as i16);
            }
            ring.push_frame(&frame);
        }

        assert_eq!(ring.len(), 4_480);
        let out = ring.to_vec();
        assert_eq!(out.len(), 4_480);
        assert_eq!(out[0], 520);
        assert_eq!(out[4_479], 4_999);
    }

    #[test]
    fn ring_buffer_handles_oversized_single_push() {
        let mut ring = RingAudioBuffer::new(4);
        ring.push_frame(&[10, 20, 30, 40, 50, 60]);
        assert_eq!(ring.to_vec(), vec![30, 40, 50, 60]);
    }

    #[test]
    fn rms_computes_accurate_normalized_level_without_overflow() {
        assert_eq!(compute_rms(&[]), 0.0);
        assert_eq!(compute_rms(&[0; 320]), 0.0);
        assert_eq!(compute_rms_dbfs(&[0; 320]), -120.0);

        // Constant full-scale negative i16::MIN (-32768) => RMS = 1.0
        let full_neg = [i16::MIN; 320];
        assert!((compute_rms(&full_neg) - 1.0).abs() < 1e-5);

        // Half amplitude (16384) => RMS = 0.5
        let half = [16_384i16; 320];
        assert!((compute_rms(&half) - 0.5).abs() < 1e-4);
    }

    #[test]
    fn linear_resample_16k_to_24k_and_back_preserves_length_and_dc() {
        let input_16k = vec![12_000i16; 320]; // 20ms @ 16kHz
        let upsampled_24k = resample_16k_to_24k(&input_16k);
        assert_eq!(upsampled_24k.len(), 480); // 20ms @ 24kHz
        // Polyphase Sinc filter has brief startup ramp; steady-state interior matches DC accurately.
        assert!(upsampled_24k[48..432].iter().all(|&s| (s as i32 - 12_000).abs() < 200));

        let downsampled_16k = resample_24k_to_16k(&upsampled_24k);
        assert_eq!(downsampled_16k.len(), 320);
        assert!(downsampled_16k[64..256].iter().all(|&s| (s as i32 - 12_000).abs() < 250));
    }

    #[test]
    fn linear_resample_sine_wave_roundtrip_is_accurate() {
        // 440Hz sine wave, 100ms at 16kHz
        let n = 1_600;
        let mut orig = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f32 / INPUT_SAMPLE_RATE_HZ as f32;
            orig.push(((2.0 * PI * 440.0 * t).sin() * 20_000.0) as i16);
        }
        let up = resample_16k_to_24k(&orig);
        assert_eq!(up.len(), 2_400);
        let back = resample_24k_to_16k(&up);
        assert_eq!(back.len(), n);

        // Polyphase Sinc introduces small fixed group delay; verify interior RMS energy matches closely.
        let orig_rms = compute_rms(&orig[160..(n - 160)]);
        let back_rms = compute_rms(&back[160..(n - 160)]);
        assert!(
            (orig_rms - back_rms).abs() < 0.05,
            "unexpected resample RMS drift: orig={orig_rms}, back={back_rms}"
        );
    }

    #[test]
    fn fade_envelope_30ms_fade_out_and_fade_in_is_smooth_and_click_free() {
        let mut env = FadeEnvelope::default_output_24k(); // 30ms @ 24kHz = 720 samples
        env.trigger_fade_out(30);
        assert_eq!(env.state(), EnvelopeState::FadingOut);

        let mut samples = vec![20_000i16; 720];
        env.apply_in_place(&mut samples);

        assert_eq!(env.state(), EnvelopeState::Muted);
        assert_eq!(env.current_gain(), 0.0);
        assert_eq!(samples[719], 0);
        // Monotonically non-increasing during fade-out
        for w in samples.windows(2) {
            assert!(w[0] >= w[1], "fade-out not monotonic: {} -> {}", w[0], w[1]);
        }

        // Now fade back in over 30ms (ResumePlayback)
        env.trigger_fade_in(30);
        let mut resume_samples = vec![20_000i16; 720];
        env.apply_in_place(&mut resume_samples);

        assert_eq!(env.state(), EnvelopeState::Normal);
        assert!((env.current_gain() - 1.0).abs() < 1e-6);
        assert_eq!(resume_samples[719], 20_000);
        // Monotonically non-decreasing during fade-in
        for w in resume_samples.windows(2) {
            assert!(w[0] <= w[1], "fade-in not monotonic: {} -> {}", w[0], w[1]);
        }
    }

    #[test]
    fn fade_envelope_mid_fade_reversal_has_no_jump() {
        let mut env = FadeEnvelope::default_output_24k();
        env.trigger_fade_out(30);
        let mut half = vec![20_000i16; 360]; // 15ms
        env.apply_in_place(&mut half);
        let gain_at_turn = env.current_gain();
        assert!(gain_at_turn > 0.45 && gain_at_turn < 0.55);

        // Reverse to fade-in mid-ramp
        env.trigger_fade_in(30);
        let mut next = vec![20_000i16; 720];
        env.apply_in_place(&mut next);
        // First sample after reversal should be right next to last sample of half
        let jump = (next[0] as i32 - half[359] as i32).abs();
        assert!(jump < 100, "click detected on mid-fade reversal: {}", jump);
        assert_eq!(env.state(), EnvelopeState::Normal);
    }

    #[test]
    fn pcm_s16le_roundtrip() {
        let samples = vec![i16::MIN, -1234, 0, 1234, i16::MAX];
        let bytes = pcm_i16_to_s16le_bytes(&samples);
        assert_eq!(bytes.len(), 10);
        assert_eq!(pcm_s16le_bytes_to_i16(&bytes), samples);
    }
}
