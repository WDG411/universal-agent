//! Lightweight zero-external-C-dependency audio DSP pipeline for 8kHz/16kHz PSTN bridging:
//! - 1st-order high-pass DC blocker (~80Hz cutoff @ 8kHz)
//! - Normalized Least Mean Squares (NLMS) adaptive echo canceller (suppresses residual
//!   far-end reflection leaking across mobile HFP or modem analog paths)
//! - Clean 8kHz <-> 16kHz resamplers and saturating two-track mixer.

/// First-order IIR DC blocking high-pass filter (`y[n] = x[n] - x[n-1] + R * y[n-1]`).
#[derive(Debug, Clone)]
pub struct DcBlocker {
    prev_x: f32,
    prev_y: f32,
    pole: f32,
}

impl Default for DcBlocker {
    fn default() -> Self {
        Self::new(0.965)
    }
}

impl DcBlocker {
    pub fn new(pole: f32) -> Self {
        Self {
            prev_x: 0.0,
            prev_y: 0.0,
            pole: pole.clamp(0.85, 0.999),
        }
    }

    pub fn process_in_place(&mut self, samples: &mut [i16]) {
        for s in samples.iter_mut() {
            let x = *s as f32;
            let y = x - self.prev_x + self.pole * self.prev_y;
            self.prev_x = x;
            self.prev_y = y;
            *s = y.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        }
    }
}

/// Time-domain NLMS adaptive echo canceller operating at 8kHz.
pub struct NlmsEchoCanceller {
    weights: Vec<f32>,
    far_history: Vec<f32>,
    cursor: usize,
    step_size: f32,
    eps: f32,
}

impl NlmsEchoCanceller {
    /// Creates an NLMS filter with `taps` coefficients (e.g. 256 taps = 32ms @ 8kHz).
    pub fn new(taps: usize, step_size: f32) -> Self {
        let len = taps.max(16);
        Self {
            weights: vec![0.0; len],
            far_history: vec![0.0; len],
            cursor: 0,
            step_size: step_size.clamp(0.01, 0.8),
            eps: 1e-4,
        }
    }

    /// Cancels echo of `far_end` (AI/user voice sent to phone) from `near_end` (audio received from phone).
    pub fn process_frame(&mut self, near_end: &[i16], far_end: &[i16], out: &mut Vec<i16>) {
        out.clear();
        out.reserve(near_end.len());
        let taps = self.weights.len();
        for (idx, &near_s) in near_end.iter().enumerate() {
            let far_s = far_end.get(idx).copied().unwrap_or(0) as f32 / 32768.0;
            let near_f = near_s as f32 / 32768.0;

            self.far_history[self.cursor] = far_s;

            let mut echo_est = 0.0f32;
            let mut power = self.eps;
            let mut hist_idx = self.cursor;
            for &w in &self.weights {
                let x = self.far_history[hist_idx];
                echo_est += w * x;
                power += x * x;
                if hist_idx == 0 {
                    hist_idx = taps - 1;
                } else {
                    hist_idx -= 1;
                }
            }

            let err = (near_f - echo_est).clamp(-1.0, 1.0);
            // Adapt weights gently when far-end energy is active and near-end isn't clipping double-talk.
            if power > 5e-4 && err.abs() < 0.75 {
                let gain = (self.step_size * err) / power;
                let mut h_idx = self.cursor;
                for w in &mut self.weights {
                    *w = (*w + gain * self.far_history[h_idx]).clamp(-1.5, 1.5);
                    if h_idx == 0 {
                        h_idx = taps - 1;
                    } else {
                        h_idx -= 1;
                    }
                }
            }

            self.cursor = (self.cursor + 1) % taps;
            out.push((err * 32767.0).round().clamp(i16::MIN as f32, i16::MAX as f32) as i16);
        }
    }
}

/// Upsamples 8kHz mono PCM to 16kHz mono PCM using stateful midpoint linear interpolation.
#[derive(Debug, Default, Clone)]
pub struct Upsampler8kTo16k {
    prev_sample: Option<i16>,
}

impl Upsampler8kTo16k {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn process(&mut self, input_8k: &[i16], out_16k: &mut Vec<i16>) {
        out_16k.clear();
        if input_8k.is_empty() {
            return;
        }
        out_16k.reserve(input_8k.len() * 2);
        let mut prev = self.prev_sample.unwrap_or(input_8k[0]);
        for &curr in input_8k {
            let mid = ((prev as i32 + curr as i32) / 2) as i16;
            out_16k.push(mid);
            out_16k.push(curr);
            prev = curr;
        }
        self.prev_sample = Some(prev);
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
    fn upsampler_doubles_sample_count_smoothly() {
        let mut up = Upsampler8kTo16k::new();
        let mut out = Vec::new();
        up.process(&[0, 1000, 2000, -1000], &mut out);
        assert_eq!(out, vec![0, 0, 500, 1000, 1500, 2000, 500, -1000]);
    }

    #[test]
    fn dc_blocker_removes_constant_offset() {
        let mut dc = DcBlocker::default();
        let mut frame = vec![4000i16; 400];
        dc.process_in_place(&mut frame);
        assert!(frame.last().copied().unwrap().abs() < 50);
    }

    #[test]
    fn nlms_attenuates_direct_scaled_echo() {
        let mut aec = NlmsEchoCanceller::new(64, 0.25);
        let far: Vec<i16> = (0..800)
            .map(|i| (((i as f32 * 0.31).sin()) * 12000.0) as i16)
            .collect();
        let near: Vec<i16> = far.iter().map(|&s| (s as f32 * 0.4) as i16).collect();
        let mut out = Vec::new();
        aec.process_frame(&near, &far, &mut out);
        let tail_in_energy: f64 = near[600..].iter().map(|&x| (x as f64).powi(2)).sum();
        let tail_out_energy: f64 = out[600..].iter().map(|&x| (x as f64).powi(2)).sum();
        assert!(tail_out_energy < tail_in_energy * 0.25);
    }
}
