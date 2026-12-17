//! Real-time 24kHz PCM playback queue and backpressured WebRTC audio pacer.
//!
//! Decouples TTS audio ingestion from the LiveKit `NativeAudioSource` feed loop,
//! supporting click-free `SoftPause` fade-out, `ResumePlayback`, and `HardCancel`
//! queue + C++ buffer clearing with zero dual-clock underruns.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use livekit::webrtc::audio_frame::AudioFrame;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use crate::audio::{EnvelopeState, FadeEnvelope, DEFAULT_FRAME_SAMPLES_24K, OUTPUT_SAMPLE_RATE_HZ};

/// Trailing micro fade-out length (4ms @ 24kHz) applied on the last frame of an utterance
/// so playout always lands smoothly on zero with no step-discontinuity click.
const TAIL_TAPER_SAMPLES_24K: usize = 96;

/// Short smooth fade-in applied on `ResumePlayback` after a `SoftPause` so resuming
/// from silence never produces an audible step-click.
const RESUME_FADE_IN_MS: u32 = 15;

/// Atomic per-turn audio progress snapshot (24kHz mono samples).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlaybackTurnStats {
    pub played_samples: u64,
    pub synthesized_samples: u64,
}

impl PlaybackTurnStats {
    #[inline]
    pub fn played_ms(&self) -> u64 {
        (self.played_samples.saturating_mul(1000)) / OUTPUT_SAMPLE_RATE_HZ as u64
    }

    #[inline]
    pub fn synthesized_ms(&self) -> u64 {
        (self.synthesized_samples.saturating_mul(1000)) / OUTPUT_SAMPLE_RATE_HZ as u64
    }
}

/// Sink abstraction allowing TTS clients to push 24kHz PCM without depending on LiveKit.
pub trait PcmAudioSink: Send + Sync {
    fn push_pcm24k(&self, pcm: &[i16]);
}

struct PlaybackInner {
    samples: VecDeque<i16>,
    soft_paused: bool,
    fade: FadeEnvelope,
    turn_synthesized_samples: u64,
    turn_played_samples: u64,
    /// Snapshot frozen at the first `clear_and_resume()` of an active turn so a
    /// concurrent barge-in (`clear_and_resume()` before `cancel()`) never zeroes
    /// out `played_samples` before `turn_executor` reads it for truncation.
    frozen_snapshot: Option<PlaybackTurnStats>,
}

/// Thread-safe 24kHz mono PCM playback buffer with fade-out/mute envelope support.
pub struct PlaybackBuffer {
    inner: Mutex<PlaybackInner>,
    is_speaking: AtomicBool,
    soft_paused: AtomicBool,
    clear_epoch: AtomicU64,
    audio_notify: Notify,
}

impl Default for PlaybackBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl PlaybackBuffer {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(PlaybackInner {
                samples: VecDeque::with_capacity(OUTPUT_SAMPLE_RATE_HZ as usize * 8),
                soft_paused: false,
                fade: FadeEnvelope::default_output_24k(),
                turn_synthesized_samples: 0,
                turn_played_samples: 0,
                frozen_snapshot: None,
            }),
            is_speaking: AtomicBool::new(false),
            soft_paused: AtomicBool::new(false),
            clear_epoch: AtomicU64::new(0),
            audio_notify: Notify::new(),
        }
    }

    pub fn push_pcm24k(&self, pcm: &[i16]) {
        if pcm.is_empty() {
            return;
        }
        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            g.samples.extend(pcm.iter().copied());
            g.turn_synthesized_samples = g
                .turn_synthesized_samples
                .saturating_add(pcm.len() as u64);
            self.is_speaking.store(true, Ordering::Relaxed);
        }
        self.audio_notify.notify_one();
    }

    pub fn pending_samples(&self) -> usize {
        self.inner
            .lock()
            .map(|g| g.samples.len())
            .unwrap_or(0)
    }

    pub fn is_speaking(&self) -> bool {
        self.is_speaking.load(Ordering::Relaxed)
    }

    pub fn is_soft_paused(&self) -> bool {
        self.soft_paused.load(Ordering::Relaxed)
    }

    pub fn clear_epoch(&self) -> u64 {
        self.clear_epoch.load(Ordering::Acquire)
    }

    /// Triggers a click-free fade-out pause. Idempotent if already soft-paused.
    pub fn soft_pause(&self, fade_out_ms: u32) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.soft_paused {
            return;
        }
        g.soft_paused = true;
        self.soft_paused.store(true, Ordering::Relaxed);
        g.fade.trigger_fade_out(fade_out_ms);
    }

    /// Resumes playback with a smooth 15ms fade-in after a brief noise / backchannel soft-pause.
    pub fn resume(&self) {
        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            g.soft_paused = false;
            self.soft_paused.store(false, Ordering::Relaxed);
            g.fade.trigger_fade_in(RESUME_FADE_IN_MS);
            if !g.samples.is_empty() {
                self.is_speaking.store(true, Ordering::Relaxed);
            }
        }
        self.audio_notify.notify_one();
    }

    /// Resets per-turn audio counters and clears any residual samples at the start of a new turn.
    ///
    /// Must only be called after the previous turn task has exited and settled its stats.
    pub fn begin_turn(&self) {
        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            g.samples.clear();
            g.soft_paused = false;
            self.soft_paused.store(false, Ordering::Relaxed);
            g.fade.reset_normal();
            self.is_speaking.store(false, Ordering::Relaxed);
            g.turn_synthesized_samples = 0;
            g.turn_played_samples = 0;
            g.frozen_snapshot = None;
            self.clear_epoch.fetch_add(1, Ordering::Release);
        }
        self.audio_notify.notify_one();
    }

    /// Returns the played/synthesized sample statistics for the current turn.
    ///
    /// If `clear_and_resume()` froze a snapshot during a hard barge-in, returns
    /// that frozen snapshot so settlement sees exact pre-clear progress.
    pub fn turn_stats(&self) -> PlaybackTurnStats {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.frozen_snapshot.unwrap_or(PlaybackTurnStats {
            played_samples: g.turn_played_samples,
            synthesized_samples: g.turn_synthesized_samples,
        })
    }

    pub fn clear_and_resume(&self) {
        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if g.frozen_snapshot.is_none() {
                g.frozen_snapshot = Some(PlaybackTurnStats {
                    played_samples: g.turn_played_samples,
                    synthesized_samples: g.turn_synthesized_samples,
                });
            }
            g.samples.clear();
            g.soft_paused = false;
            self.soft_paused.store(false, Ordering::Relaxed);
            g.fade.reset_normal();
            self.is_speaking.store(false, Ordering::Relaxed);
            self.clear_epoch.fetch_add(1, Ordering::Release);
        }
        self.audio_notify.notify_one();
    }

    /// Pops one 20ms frame (`out.len()` samples) using bulk slice copies from `VecDeque`.
    ///
    /// Returns `false` when the queue is empty or muted during `SoftPause`.
    pub fn pop_frame_20ms(&self, out: &mut [i16]) -> bool {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.samples.is_empty() {
            self.is_speaking.store(false, Ordering::Relaxed);
            return false;
        }
        if g.soft_paused && matches!(g.fade.state(), EnvelopeState::Muted) {
            return false;
        }

        let n = out.len().min(g.samples.len());
        let (front, back) = g.samples.as_slices();
        let first = n.min(front.len());
        out[..first].copy_from_slice(&front[..first]);
        if n > first {
            let second = n - first;
            out[first..n].copy_from_slice(&back[..second]);
        }
        g.samples.drain(..n);
        g.turn_played_samples = g.turn_played_samples.saturating_add(n as u64);

        if n < out.len() {
            out[n..].fill(0);
        }

        g.fade.apply_in_place(out);
        if g.samples.is_empty() {
            self.is_speaking.store(false, Ordering::Relaxed);
        }
        true
    }
}

impl PcmAudioSink for PlaybackBuffer {
    fn push_pcm24k(&self, pcm: &[i16]) {
        PlaybackBuffer::push_pcm24k(self, pcm);
    }
}

/// Applies a short raised-cosine fade-out over the last active samples of a trailing frame
/// so playout never drops abruptly from a high amplitude to zero.
fn apply_tail_taper(buf: &mut [i16], taper_samples: usize) {
    let Some(last_nz) = buf.iter().rposition(|&s| s != 0) else {
        return;
    };
    let end = last_nz + 1;
    let len = end.min(taper_samples);
    if len <= 1 {
        buf[last_nz] = 0;
        return;
    }
    let start = end - len;
    for (idx, sample) in buf[start..end].iter_mut().enumerate() {
        let progress = (idx + 1) as f32 / len as f32;
        let gain = 0.5 * (1.0 + (PI * progress).cos());
        *sample = (*sample as f32 * gain)
            .round()
            .clamp(i16::MIN as f32, i16::MAX as f32) as i16;
    }
}

/// Spawns the backpressured audio pacer feeding `NativeAudioSource`.
///
/// Instead of fighting WebRTC C++'s 10ms `RepeatingTaskHandle` with a second independent
/// `tokio::time::interval(20ms)` (which causes clock-jitter underruns and 10ms silence pops),
/// this pacer relies directly on `NativeAudioSource::capture_frame().await` backpressure
/// (maintaining a jitter-proof 60ms cushion) and sleeps event-driven on `audio_notify` when idle.
pub fn spawn_audio_pacer(
    source: NativeAudioSource,
    playback: Arc<PlaybackBuffer>,
    cancel: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut buf = vec![0i16; DEFAULT_FRAME_SAMPLES_24K];
        let mut last_clear_epoch = playback.clear_epoch();
        loop {
            if cancel.is_cancelled() {
                break;
            }
            let epoch = playback.clear_epoch();
            if epoch != last_clear_epoch {
                source.clear_buffer();
                last_clear_epoch = epoch;
            }
            if playback.pop_frame_20ms(&mut buf) {
                if !playback.is_speaking() {
                    apply_tail_taper(&mut buf, TAIL_TAPER_SAMPLES_24K);
                }
                let frame = AudioFrame {
                    data: Cow::Borrowed(&buf),
                    sample_rate: OUTPUT_SAMPLE_RATE_HZ,
                    num_channels: 1,
                    samples_per_channel: DEFAULT_FRAME_SAMPLES_24K as u32,
                };
                tokio::select! {
                    _ = cancel.cancelled() => {
                        source.clear_buffer();
                        break;
                    }
                    _ = source.capture_frame(&frame) => {}
                }
            } else {
                tokio::select! {
                    _ = cancel.cancelled() => {
                        source.clear_buffer();
                        break;
                    }
                    _ = playback.audio_notify.notified() => {}
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_and_pop_20ms_frames_preserves_order_and_zero_pads_tail() {
        let pb = PlaybackBuffer::new();
        assert!(!pb.is_speaking());
        assert_eq!(pb.pending_samples(), 0);

        let input: Vec<i16> = (1..=600).collect();
        pb.push_pcm24k(&input);
        assert!(pb.is_speaking());
        assert_eq!(pb.pending_samples(), 600);

        let mut frame1 = vec![0i16; DEFAULT_FRAME_SAMPLES_24K];
        assert!(pb.pop_frame_20ms(&mut frame1));
        assert_eq!(frame1[0], 1);
        assert_eq!(frame1[479], 480);
        assert!(pb.is_speaking());
        assert_eq!(pb.pending_samples(), 120);

        let mut frame2 = vec![99i16; DEFAULT_FRAME_SAMPLES_24K];
        assert!(pb.pop_frame_20ms(&mut frame2));
        assert_eq!(frame2[0], 481);
        assert_eq!(frame2[119], 600);
        assert!(frame2[120..].iter().all(|&s| s == 0));
        assert!(!pb.is_speaking());
        assert_eq!(pb.pending_samples(), 0);

        assert!(!pb.pop_frame_20ms(&mut frame2));
    }

    #[test]
    fn soft_pause_fades_out_to_muted_and_resume_restores_playback() {
        let pb = PlaybackBuffer::new();
        // 30ms fade-out at 24kHz = 720 samples (< 2 frames of 480 samples).
        pb.push_pcm24k(&vec![10_000i16; DEFAULT_FRAME_SAMPLES_24K * 4]);
        pb.soft_pause(30);

        let mut frame = vec![0i16; DEFAULT_FRAME_SAMPLES_24K];
        assert!(pb.pop_frame_20ms(&mut frame));
        assert!(frame[0] > frame[479]);

        // Second frame finishes fade-out and enters Muted.
        assert!(pb.pop_frame_20ms(&mut frame));
        assert_eq!(frame[479], 0);

        // Once muted under soft_pause, further pops yield false without draining remaining audio.
        let remaining_before = pb.pending_samples();
        assert!(!pb.pop_frame_20ms(&mut frame));
        assert_eq!(pb.pending_samples(), remaining_before);

        // Resume restores playback with a smooth 15ms (360-sample) fade-in from silence.
        pb.resume();
        assert!(pb.pop_frame_20ms(&mut frame));
        assert!(frame[0] < 1000, "resume should start smoothly from muted, got {}", frame[0]);
        assert!(frame[0] < frame[180]);
        assert!(frame[180] < frame[359]);
        assert_eq!(frame[479], 10_000);
    }

    #[test]
    fn clear_and_resume_drops_buffered_audio_and_clears_speaking_flag() {
        let pb = PlaybackBuffer::new();
        pb.push_pcm24k(&vec![5_000i16; 1000]);
        pb.soft_pause(30);
        assert!(pb.is_speaking());

        pb.clear_and_resume();
        assert!(!pb.is_speaking());
        assert_eq!(pb.pending_samples(), 0);

        let mut frame = vec![0i16; DEFAULT_FRAME_SAMPLES_24K];
        assert!(!pb.pop_frame_20ms(&mut frame));
    }

    #[test]
    fn pop_frame_across_ring_wraparound_copies_both_slices_accurately() {
        let pb = PlaybackBuffer::new();
        // Push and drain repeatedly to force VecDeque internal wraparound across two slices.
        let mut frame = vec![0i16; DEFAULT_FRAME_SAMPLES_24K];
        let mut next_val: i16 = 1;
        for _ in 0..450 {
            let chunk: Vec<i16> = (0..500)
                .map(|_| {
                    let v = next_val;
                    next_val = next_val.wrapping_add(1);
                    v
                })
                .collect();
            pb.push_pcm24k(&chunk);
            assert!(pb.pop_frame_20ms(&mut frame));
        }

        // Verify monotonicity of remaining buffered samples across potential split slices.
        let mut prev: Option<i16> = None;
        while pb.pop_frame_20ms(&mut frame) {
            for &s in &frame {
                if s == 0 && pb.pending_samples() == 0 {
                    break;
                }
                if let Some(p) = prev {
                    assert_eq!(s, p.wrapping_add(1));
                }
                prev = Some(s);
            }
        }
    }

    #[test]
    fn barge_in_cough_resume_and_150ms_hard_cancel_with_playback_buffer_never_deadlock() {
        use crate::turn::{BargeInAction, BargeInController, TurnConfig};

        let pb = PlaybackBuffer::new();
        let mut ctrl = BargeInController::new(TurnConfig::default());
        let mut frame = vec![0i16; DEFAULT_FRAME_SAMPLES_24K];

        // 1. Brief 40ms cough while speaking -> SoftPause -> ResumePlayback -> drains to 0
        pb.push_pcm24k(&vec![9_000i16; DEFAULT_FRAME_SAMPLES_24K * 6]);
        let cough_frames = [true, true, false];
        let mut actions = Vec::new();
        for &speaking in &cough_frames {
            if pb.is_speaking() {
                ctrl.start_speaking();
            } else if !pb.is_soft_paused() {
                ctrl.finish_speaking();
            }
            let act = ctrl.on_frame(20, speaking, false);
            match act {
                BargeInAction::SoftPause { fade_out_ms } => pb.soft_pause(fade_out_ms),
                BargeInAction::ResumePlayback => pb.resume(),
                BargeInAction::HardCancel => pb.clear_and_resume(),
                BargeInAction::None => {}
            }
            let _ = pb.pop_frame_20ms(&mut frame);
            actions.push(act);
        }
        assert_eq!(
            actions,
            vec![
                BargeInAction::SoftPause { fade_out_ms: 30 },
                BargeInAction::None,
                BargeInAction::ResumePlayback,
            ]
        );
        assert!(!pb.is_soft_paused());
        // Remaining audio must drain cleanly to 0 (no pending_samples() > 0 deadlock)
        let mut drained = 0;
        while pb.pop_frame_20ms(&mut frame) {
            drained += 1;
            assert!(drained < 20);
        }
        assert_eq!(pb.pending_samples(), 0);
        assert!(!pb.is_speaking());

        // 2. Sustained 220ms (>= default hard_cancel_confirm_ms) speech -> single SoftPause then HardCancel
        pb.push_pcm24k(&vec![9_000i16; DEFAULT_FRAME_SAMPLES_24K * 14]);
        let mut soft_pauses = 0;
        let mut hard_cancels = 0;
        for _ in 0..11 {
            if pb.is_speaking() {
                ctrl.start_speaking();
            } else if !pb.is_soft_paused() {
                ctrl.finish_speaking();
            }
            match ctrl.on_frame(20, true, false) {
                BargeInAction::SoftPause { fade_out_ms } => {
                    soft_pauses += 1;
                    pb.soft_pause(fade_out_ms);
                }
                BargeInAction::HardCancel => {
                    hard_cancels += 1;
                    pb.clear_and_resume();
                }
                _ => {}
            }
            let _ = pb.pop_frame_20ms(&mut frame);
        }
        assert_eq!(soft_pauses, 1);
        assert_eq!(hard_cancels, 1);
        assert_eq!(pb.pending_samples(), 0);
        assert!(!pb.is_speaking());
        assert!(!pb.is_soft_paused());
    }

    #[test]
    fn clear_and_resume_preserves_frozen_turn_stats_until_begin_turn() {
        let pb = PlaybackBuffer::new();
        pb.begin_turn();
        pb.push_pcm24k(&vec![6_000i16; DEFAULT_FRAME_SAMPLES_24K * 10]);

        let mut frame = vec![0i16; DEFAULT_FRAME_SAMPLES_24K];
        for _ in 0..3 {
            assert!(pb.pop_frame_20ms(&mut frame));
        }

        // Simulate uplink HardCancel calling clear_and_resume() BEFORE turn_executor reads stats.
        pb.clear_and_resume();
        // A late TTS chunk pushed before cancel propagation must not corrupt the frozen snapshot.
        pb.push_pcm24k(&vec![1_000i16; DEFAULT_FRAME_SAMPLES_24K]);
        // A second clear_and_resume() must also keep the original frozen snapshot intact.
        pb.clear_and_resume();

        let snap = pb.turn_stats();
        assert_eq!(snap.played_samples, (DEFAULT_FRAME_SAMPLES_24K * 3) as u64);
        assert_eq!(snap.synthesized_samples, (DEFAULT_FRAME_SAMPLES_24K * 10) as u64);
        assert_eq!(snap.played_ms(), 60);
        assert_eq!(snap.synthesized_ms(), 200);

        // Next turn calls begin_turn(), cleanly resetting stats and unfreezing.
        pb.begin_turn();
        let fresh = pb.turn_stats();
        assert_eq!(fresh, PlaybackTurnStats::default());
    }

    #[test]
    fn clear_epoch_increments_and_tail_taper_ramps_to_zero() {
        let pb = PlaybackBuffer::new();
        assert_eq!(pb.clear_epoch(), 0);
        pb.clear_and_resume();
        assert_eq!(pb.clear_epoch(), 1);

        let mut frame = vec![12_000i16; 200];
        frame.extend_from_slice(&vec![0i16; 280]);
        apply_tail_taper(&mut frame, TAIL_TAPER_SAMPLES_24K);
        assert_eq!(frame[0], 12_000);
        assert!(frame[150] < 12_000 && frame[150] > 0);
        assert_eq!(frame[199], 0);
        assert_eq!(frame[200], 0);
    }
}
