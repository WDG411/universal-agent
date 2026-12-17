//! Audio queue and LiveKit DataChannel helpers for `bridge_session`.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use livekit::prelude::*;
use livekit::webrtc::audio_frame::AudioFrame;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::audio_dsp::{mix_pcm_saturating, AudioDiagnosticsTracker, WebRtcPstnAudioProcessor};
use crate::bridge_session::StartBridgeCallRequest;
use crate::recorder::{CallAudioRecorder, FinishedRecording};

pub(crate) fn spawn_downlink_track_reader(
    mut stream: NativeAudioStream,
    queue: Arc<Mutex<VecDeque<i16>>>,
    cancel: CancellationToken,
) {
    tokio::spawn(async move {
        loop {
            let maybe_frame = tokio::select! {
                _ = cancel.cancelled() => None,
                f = stream.next() => f,
            };
            let Some(frame) = maybe_frame else { break };
            let samples: &[i16] = frame.data.as_ref();
            if samples.is_empty() {
                continue;
            }
            if let Ok(mut g) = queue.lock() {
                // Allow up to 600ms (9600 samples @ 16kHz) burst buffering so opening TTS packets
                // are never head-clipped before SCO pacing catches up.
                if g.len() > 9600 {
                    let drop_n = g.len() - 4800;
                    g.drain(..drop_n);
                }
                g.extend(samples.iter().copied());
            }
        }
    });
}

pub(crate) fn pop_pcm_slice(queue: &Arc<Mutex<VecDeque<i16>>>, out: &mut [i16]) {
    if let Ok(mut g) = queue.lock() {
        for dst in out.iter_mut() {
            *dst = g.pop_front().unwrap_or(0);
        }
    } else {
        out.fill(0);
    }
}

pub(crate) fn push_bounded_pcm(queue: &Arc<Mutex<VecDeque<i16>>>, samples: &[i16], max_len: usize) {
    if samples.is_empty() {
        return;
    }
    if let Ok(mut g) = queue.lock() {
        if g.len().saturating_add(samples.len()) > max_len {
            let target_keep = max_len / 2;
            let drop_n = g.len().saturating_sub(target_keep);
            if drop_n > 0 {
                g.drain(..drop_n);
            }
        }
        g.extend(samples.iter().copied());
    }
}

fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) async fn publish_call_state(
    room: &Arc<Room>,
    seq: &Arc<AtomicU64>,
    meta: &StartBridgeCallRequest,
    driver: &str,
    state: &str,
    reason: &str,
    duration_ms: u64,
) {
    let payload = serde_json::json!({
        "seq": seq.fetch_add(1, Ordering::Relaxed),
        "timestamp_ms": now_epoch_ms(),
        "call_state": {
            "call_id": meta.call_id,
            "state": state,
            "phone_number": meta.phone_number,
            "contact_name": meta.contact_name,
            "driver": driver,
            "reason": reason,
            "duration_ms": duration_ms,
        }
    });
    publish_json_packet(room, payload.to_string()).await;
}

pub(crate) async fn publish_dtmf_sent(
    room: &Arc<Room>,
    seq: &Arc<AtomicU64>,
    call_id: &str,
    digit: char,
) {
    let payload = serde_json::json!({
        "seq": seq.fetch_add(1, Ordering::Relaxed),
        "timestamp_ms": now_epoch_ms(),
        "dtmf_sent": { "call_id": call_id, "digit": digit.to_string() }
    });
    publish_json_packet(room, payload.to_string()).await;
}

pub(crate) async fn publish_json_packet(room: &Arc<Room>, json_str: String) {
    let packet = DataPacket {
        payload: json_str.into_bytes(),
        reliable: true,
        destination_identities: Vec::new(),
        topic: None,
    };
    let _ = room.local_participant().publish_data(packet).await;
}

pub(crate) fn spawn_downlink_mixer(
    agent_q: Arc<Mutex<VecDeque<i16>>>,
    user_q: Arc<Mutex<VecDeque<i16>>>,
    rec_remote_q: Arc<Mutex<VecDeque<i16>>>,
    recorder: CallAudioRecorder,
    apm_shared: Arc<Mutex<WebRtcPstnAudioProcessor>>,
    diag_shared: Arc<Mutex<AudioDiagnosticsTracker>>,
    call_answered: Arc<AtomicBool>,
    tx_phone: mpsc::Sender<Vec<i16>>,
    cancel: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_millis(20));
        let mut a_buf = [0i16; 320];
        let mut u_buf = [0i16; 320];
        let mut r_buf = [0i16; 320];
        let mut mixed = vec![0i16; 320];
        let mut rec_mono = [0i16; 320];
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = ticker.tick() => {
                    pop_pcm_slice(&agent_q, &mut a_buf);
                    pop_pcm_slice(&user_q, &mut u_buf);
                    if call_answered.load(Ordering::Relaxed) {
                        mix_pcm_saturating(&a_buf, &u_buf, &mut mixed);
                        if let Ok(mut apm) = apm_shared.lock() {
                            let (far_sq, far_n) = apm.feed_far_16k(&mixed);
                            if let Ok(mut diag) = diag_shared.lock() {
                                diag.record_far(far_sq, far_n);
                            }
                        }
                        pop_pcm_slice(&rec_remote_q, &mut r_buf);
                        mix_pcm_saturating(&r_buf, &mixed, &mut rec_mono);
                        recorder.push_mono_frame(&rec_mono);
                    } else {
                        mixed.fill(0);
                    }
                    let _ = tx_phone.try_send(mixed.clone());
                }
            }
        }
    })
}

pub(crate) fn spawn_uplink_processor(
    mut rx_from_phone_16k: mpsc::Receiver<Vec<i16>>,
    uplink_source: NativeAudioSource,
    apm_shared: Arc<Mutex<WebRtcPstnAudioProcessor>>,
    diag_shared: Arc<Mutex<AudioDiagnosticsTracker>>,
    call_answered: Arc<AtomicBool>,
    rec_remote_q: Arc<Mutex<VecDeque<i16>>>,
    cancel: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut pcm_16k = Vec::with_capacity(320);
        loop {
            let maybe_chunk = tokio::select! {
                _ = cancel.cancelled() => None,
                c = rx_from_phone_16k.recv() => c,
            };
            let Some(near_16k) = maybe_chunk else {
                break;
            };
            if call_answered.load(Ordering::Relaxed) {
                if let Ok(mut apm) = apm_shared.lock() {
                    let (near_sq, out_sq, samples) = apm.process_near_16k(&near_16k, &mut pcm_16k);
                    let errs = apm.apm_errors();
                    if let Ok(mut diag) = diag_shared.lock() {
                        diag.record_near_out(near_sq, out_sq, samples, errs);
                    }
                }
                push_bounded_pcm(&rec_remote_q, &pcm_16k, 4800);
            } else {
                pcm_16k.resize(near_16k.len(), 0);
                pcm_16k.fill(0);
            }
            if !pcm_16k.is_empty() {
                let frame = AudioFrame {
                    data: Cow::Borrowed(&pcm_16k),
                    sample_rate: 16_000,
                    num_channels: 1,
                    samples_per_channel: pcm_16k.len() as u32,
                };
                let _ = uplink_source.capture_frame(&frame).await;
            }
        }
        let errs = apm_shared.lock().map(|a| a.apm_errors()).unwrap_or(0);
        if let Ok(mut diag) = diag_shared.lock() {
            diag.flush_final(errs);
        }
    })
}

pub(crate) async fn notify_gateway_call_answered(
    http: &reqwest::Client,
    gateway_base_url: &str,
    internal_secret: &str,
    call_id: &str,
) {
    if gateway_base_url.trim().is_empty() || internal_secret.trim().is_empty() {
        return;
    }
    let url = format!(
        "{}/api/pstn/internal/call-answered",
        gateway_base_url.trim_end_matches('/')
    );
    let body = serde_json::json!({ "call_id": call_id });
    let _ = http
        .post(&url)
        .header("x-internal-secret", internal_secret)
        .json(&body)
        .send()
        .await;
}

pub(crate) async fn notify_gateway_call_ended(
    http: &reqwest::Client,
    gateway_base_url: &str,
    internal_secret: &str,
    meta: &StartBridgeCallRequest,
    final_state: &str,
    reason: &str,
    duration_ms: u64,
    recording: Option<&FinishedRecording>,
) {
    if gateway_base_url.trim().is_empty() || internal_secret.trim().is_empty() {
        return;
    }
    let url = format!(
        "{}/api/pstn/internal/call-ended",
        gateway_base_url.trim_end_matches('/')
    );
    let body = serde_json::json!({
        "call_id": meta.call_id,
        "thread_id": meta.thread_id,
        "room_name": meta.room_name,
        "phone_number": meta.phone_number,
        "contact_name": meta.contact_name,
        "state": final_state,
        "reason": reason,
        "duration_ms": duration_ms,
        "recording_wav_path": recording.map(|r| r.wav_path.as_str()),
        "recording_duration_ms": recording.map(|r| r.duration_ms).unwrap_or(0),
    });
    let _ = http
        .post(&url)
        .header("x-internal-secret", internal_secret)
        .json(&body)
        .send()
        .await;
}
