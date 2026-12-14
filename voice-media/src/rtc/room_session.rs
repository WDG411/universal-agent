//! LiveKit room lifecycle, idle-deadline tracking, and uplink track management.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use livekit::options::TrackPublishOptions;
use livekit::prelude::*;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use livekit::webrtc::prelude::{AudioSourceOptions, RtcAudioSource};
use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

use crate::asr_pipeline::AsrMode;
use crate::audio::OUTPUT_SAMPLE_RATE_HZ;
use crate::playback::{spawn_audio_pacer, PlaybackBuffer};
use crate::rtc::registry::{JoinSessionRequest, VoiceEngine};
use crate::rtc::turn_executor::spawn_turn_executor;
use crate::rtc::uplink::spawn_uplink_audio_pipeline;
use crate::rtc::SignalingBus;
use crate::rtc_control::{handle_client_control_frame, MutableSessionState};
use crate::signaling::SignalingPayload;

const ROOM_IDLE_TIMEOUT: Duration = Duration::from_secs(600);

/// Refreshes the shared activity timestamp so active voice/ASR conversations
/// are never prematurely terminated by the 10-minute idle timer.
pub(crate) fn touch_activity(last_activity: &Arc<Mutex<Instant>>) {
    if let Ok(mut guard) = last_activity.lock() {
        *guard = Instant::now();
    }
}

pub(crate) async fn run_room_session(
    engine: &VoiceEngine,
    req: JoinSessionRequest,
    session_cancel: CancellationToken,
) -> Result<(), String> {
    let room_name = req.room_name.clone();
    eprintln!(
        "[voice-media] joining room={} session={} url={} voice={}",
        room_name, req.session_id, req.livekit_url, req.voice_id
    );

    let (room, mut events) = Room::connect(
        &req.livekit_url,
        &req.agent_token,
        RoomOptions::default(),
    )
    .await
    .map_err(|e| format!("Room::connect failed: {}", e))?;

    let room = Arc::new(room);
    eprintln!(
        "[voice-media] connected to room={} as identity={}",
        room_name,
        room.local_participant().identity()
    );

    // Publish dedicated 24kHz mono WebRTC audio track for assistant voice output.
    let audio_source =
        NativeAudioSource::new(AudioSourceOptions::default(), OUTPUT_SAMPLE_RATE_HZ, 1, 1000);
    let local_track = LocalAudioTrack::create_audio_track(
        "agent-voice",
        RtcAudioSource::Native(audio_source.clone()),
    );
    let mut pub_opts = TrackPublishOptions::default();
    pub_opts.source = TrackSource::Microphone;
    room.local_participant()
        .publish_track(LocalTrack::Audio(local_track), pub_opts)
        .await
        .map_err(|e| format!("publish_track failed: {}", e))?;

    // Proactively pre-warm upstream LLM HTTP/2 pool + prompt cache and CosyVoice2 GPU
    // as soon as the voice room is established so Turn 1/2 skip cold-start overhead.
    engine.spawn_session_warmup(
        "room_join",
        req.conversation_id.clone(),
        req.user_jwt.clone(),
        req.voice_id.clone(),
        serde_json::Map::new(),
    );

    let playback = Arc::new(PlaybackBuffer::new());
    let pacer_handle = spawn_audio_pacer(audio_source, playback.clone(), session_cancel.clone());

    let signaling = SignalingBus::new(room.clone());
    let initial_asr_mode = if req.asr_mode.trim().is_empty() {
        None
    } else {
        Some(AsrMode::parse(&req.asr_mode))
    };
    let session_state = Arc::new(Mutex::new(MutableSessionState::new(
        req.conversation_id.clone(),
        &req.voice_id,
        req.speed,
        initial_asr_mode,
    )));
    let active_turn_cancel: Arc<Mutex<Option<(String, CancellationToken)>>> =
        Arc::new(Mutex::new(None));
    let speech_end_notify = Arc::new(Notify::new());
    let last_activity = Arc::new(Mutex::new(Instant::now()));

    // Channel for triggering assistant turns (from either Sherpa ASR or client text_turn).
    let (turn_tx, turn_rx) = mpsc::channel::<(String, bool)>(16);

    let turn_task = spawn_turn_executor(
        engine.clone(),
        signaling.clone(),
        playback.clone(),
        session_state.clone(),
        active_turn_cancel.clone(),
        last_activity.clone(),
        req.user_jwt.clone(),
        turn_rx,
        session_cancel.clone(),
    );

    // If a remote participant is already in the room, greet with session_ready.
    if !room.remote_participants().is_empty() {
        signaling
            .publish(SignalingPayload::SessionReady {
                session_id: req.session_id.clone(),
                output_sample_rate: OUTPUT_SAMPLE_RATE_HZ,
            })
            .await;
    }

    let mut saw_remote_participant = !room.remote_participants().is_empty();
    let mut active_uplink_cancel: Option<CancellationToken> = None;

    // Main LiveKit event loop
    loop {
        let idle_deadline = {
            let last = last_activity
                .lock()
                .map(|g| *g)
                .unwrap_or_else(|_| Instant::now());
            last + ROOM_IDLE_TIMEOUT
        };
        let sleep_dur = idle_deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_secs(5));

        let ev = tokio::select! {
            _ = session_cancel.cancelled() => break,
            _ = tokio::time::sleep(sleep_dur) => {
                let expired = last_activity
                    .lock()
                    .map(|g| g.elapsed() >= ROOM_IDLE_TIMEOUT)
                    .unwrap_or(false);
                if expired {
                    eprintln!("[voice-media] room={} idle timeout", room_name);
                    break;
                }
                continue;
            }
            maybe_ev = events.recv() => match maybe_ev {
                Some(e) => e,
                None => break,
            }
        };

        match ev {
            RoomEvent::ParticipantConnected(p) => {
                saw_remote_participant = true;
                touch_activity(&last_activity);
                eprintln!(
                    "[voice-media] room={} participant connected: {}",
                    room_name,
                    p.identity()
                );
            }
            RoomEvent::ParticipantActive(p) => {
                saw_remote_participant = true;
                touch_activity(&last_activity);
                eprintln!(
                    "[voice-media] room={} participant active: {}",
                    room_name,
                    p.identity()
                );
                signaling
                    .publish(SignalingPayload::SessionReady {
                        session_id: req.session_id.clone(),
                        output_sample_rate: OUTPUT_SAMPLE_RATE_HZ,
                    })
                    .await;
            }
            RoomEvent::ParticipantDisconnected(p) => {
                eprintln!(
                    "[voice-media] room={} participant disconnected: {}",
                    room_name,
                    p.identity()
                );
                if saw_remote_participant && room.remote_participants().is_empty() {
                    break;
                }
            }
            RoomEvent::Disconnected { reason } => {
                eprintln!("[voice-media] room={} disconnected: {:?}", room_name, reason);
                break;
            }
            RoomEvent::TrackSubscribed {
                track: RemoteTrack::Audio(remote_audio),
                participant,
                ..
            } => {
                touch_activity(&last_activity);
                eprintln!(
                    "[voice-media] room={} subscribed audio track from {}",
                    room_name,
                    participant.identity()
                );
                // Cancel any previous uplink pipeline before spawning a new one to avoid
                // concurrent multi-track VAD/ASR/barge-in conflicts.
                if let Some(prev_cancel) = active_uplink_cancel.take() {
                    prev_cancel.cancel();
                }
                let uplink_cancel = session_cancel.child_token();
                active_uplink_cancel = Some(uplink_cancel.clone());

                let audio_stream = NativeAudioStream::new(remote_audio.rtc_track(), 16_000, 1);
                spawn_uplink_audio_pipeline(
                    room_name.clone(),
                    audio_stream,
                    engine.cfg.asr_factory.clone(),
                    engine.turn_detector.clone(),
                    signaling.clone(),
                    playback.clone(),
                    session_state.clone(),
                    active_turn_cancel.clone(),
                    turn_tx.clone(),
                    speech_end_notify.clone(),
                    last_activity.clone(),
                    uplink_cancel,
                );
                // Re-emit SessionReady once uplink ASR is actively subscribed so clients know
                // the server is ready to hear the user's very first utterance.
                signaling
                    .publish(SignalingPayload::SessionReady {
                        session_id: req.session_id.clone(),
                        output_sample_rate: OUTPUT_SAMPLE_RATE_HZ,
                    })
                    .await;
            }
            RoomEvent::DataReceived { payload, .. } => {
                touch_activity(&last_activity);
                if let Ok(raw) = std::str::from_utf8(&payload) {
                    handle_client_control_frame(
                        raw,
                        &req.session_id,
                        &signaling,
                        &playback,
                        &session_state,
                        &active_turn_cancel,
                        &turn_tx,
                        &speech_end_notify,
                    )
                    .await;
                }
            }
            _ => {}
        }
    }

    if let Some(prev_cancel) = active_uplink_cancel.take() {
        prev_cancel.cancel();
    }
    session_cancel.cancel();
    let _ = room.close().await;
    pacer_handle.abort();
    turn_task.abort();
    Ok(())
}
