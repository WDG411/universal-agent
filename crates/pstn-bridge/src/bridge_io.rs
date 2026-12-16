//! Audio queue and LiveKit DataChannel helpers for `bridge_session`.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use livekit::prelude::*;
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use tokio_util::sync::CancellationToken;

use crate::bridge_session::StartBridgeCallRequest;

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
                if g.len() > 4800 {
                    let drop_n = g.len() - 2400;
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
