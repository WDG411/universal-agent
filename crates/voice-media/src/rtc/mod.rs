//! Industrial-grade LiveKit WebRTC full-duplex voice media engine.
//!
//! Modularized architecture:
//! - `SignalingBus` (this module): decoupled DataChannel event publisher (`Arc<Room>` + `AtomicU64`)
//! - `registry`: `VoiceEngine`, `VoiceEngineConfig`, RAII session registry
//! - `room_session`: LiveKit room lifecycle, idle-deadline tracking, uplink track lifecycle
//! - `uplink`: 16kHz uplink audio ingestion (`Silero VAD v5` + ASR + two-stage Barge-In)
//! - `turn_executor`: strictly serialized assistant turns (`GatewayLlmClient` -> `TtsClient`)
//! - `turn_tts`: TTS streaming synthesis task & playout drain helpers

pub mod registry;
pub mod room_session;
pub mod turn_executor;
mod turn_tts;
pub mod uplink;
mod uplink_asr;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use livekit::prelude::{DataPacket, Room};

use crate::signaling::{ClientControlCommand, SignalingPayload, VoiceSignalingEvent};

pub use registry::{
    JoinSessionRequest, JoinSessionResponse, LeaveSessionRequest, VoiceEngine, VoiceEngineConfig,
};

/// Decoupled LiveKit DataChannel signaling publisher.
///
/// Encapsulates `Arc<Room>` and the monotonic sequence counter `AtomicU64` so
/// `rtc_control`, `uplink`, `room_session`, and `turn_executor` share one
/// unidirectional event bus with zero circular dependencies.
#[derive(Clone)]
pub struct SignalingBus {
    room: Option<Arc<Room>>,
    seq: Arc<AtomicU64>,
}

impl SignalingBus {
    pub fn new(room: Arc<Room>) -> Self {
        Self {
            room: Some(room),
            seq: Arc::new(AtomicU64::new(1)),
        }
    }

    #[cfg(test)]
    pub fn detached() -> Self {
        Self {
            room: None,
            seq: Arc::new(AtomicU64::new(1)),
        }
    }

    /// Allocates the next monotonic sequence number and wraps `payload` in a timestamped event.
    pub fn next_event(&self, payload: SignalingPayload) -> VoiceSignalingEvent {
        let s = self.seq.fetch_add(1, Ordering::Relaxed);
        let ts_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        VoiceSignalingEvent::new(s, ts_ms, payload)
    }

    /// Serializes `payload` and publishes it over the LiveKit reliable DataChannel.
    pub async fn publish(&self, payload: SignalingPayload) {
        let ev = self.next_event(payload);
        let Some(ref room) = self.room else {
            return;
        };
        let packet = DataPacket {
            payload: ev.to_json().into_bytes(),
            reliable: true,
            destination_identities: Vec::new(),
            topic: None,
        };
        let _ = room.local_participant().publish_data(packet).await;
    }

    /// Publishes a flat control command frame (e.g. `send_dtmf` or `hangup_call`) to room peers.
    pub async fn publish_command(&self, cmd: &ClientControlCommand) {
        let Some(ref room) = self.room else {
            return;
        };
        let packet = DataPacket {
            payload: cmd.to_json().into_bytes(),
            reliable: true,
            destination_identities: Vec::new(),
            topic: None,
        };
        let _ = room.local_participant().publish_data(packet).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signaling_bus_assigns_monotonic_sequences_and_valid_json() {
        let bus = SignalingBus::detached();
        let e1 = bus.next_event(SignalingPayload::TurnStart {
            turn_id: "t-1".to_string(),
        });
        let e2 = bus.next_event(SignalingPayload::ResumePlayback {
            turn_id: "t-1".to_string(),
        });
        assert_eq!(e1.seq, 1);
        assert_eq!(e2.seq, 2);
        assert_eq!(VoiceSignalingEvent::from_json(&e1.to_json()).unwrap(), e1);
        assert_eq!(VoiceSignalingEvent::from_json(&e2.to_json()).unwrap(), e2);
    }
}
