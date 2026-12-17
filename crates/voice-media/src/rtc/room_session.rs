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
use crate::rtc::turn_executor::{spawn_turn_executor, TurnExecutorDeps};
use crate::rtc::uplink::spawn_uplink_audio_pipeline;
use crate::rtc::SignalingBus;
use crate::rtc_control::{handle_client_control_frame, MutableSessionState, TurnTrigger};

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
    // Use a 60ms internal queue so NativeAudioSource::capture_frame() backpressure paces
    // directly against WebRTC C++'s high-precision 10ms clock with a jitter-proof cushion
    // (eliminating dual-clock underrun silence pops while keeping hard-cancel <= 20ms).
    let audio_source =
        NativeAudioSource::new(AudioSourceOptions::default(), OUTPUT_SAMPLE_RATE_HZ, 1, 60);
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
        req.models.clone(),
        req.system_prompt_override.clone(),
    );

    let playback = Arc::new(PlaybackBuffer::new());
    let pacer_handle = spawn_audio_pacer(audio_source, playback.clone(), session_cancel.clone());

    let signaling = SignalingBus::new(room.clone());
    let initial_asr_mode = if req.asr_mode.trim().is_empty() {
        None
    } else {
        Some(AsrMode::parse(&req.asr_mode))
    };
    let mut init_state = MutableSessionState::new(
        req.conversation_id.clone(),
        &req.voice_id,
        req.speed,
        initial_asr_mode,
    );
    if !req.models.is_empty() {
        init_state.models = req.models.clone();
    }
    if !req.kb_ids.is_empty() {
        init_state.kb_ids = req
            .kb_ids
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }
    if let Some(ref mode) = req.call_mode {
        if !mode.trim().is_empty() {
            init_state.call_mode = mode.trim().to_string();
        }
    }
    init_state.system_prompt_override = req
        .system_prompt_override
        .clone()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    init_state.opening_line = req
        .opening_line
        .clone()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    init_state.call_id = req.call_id.clone().unwrap_or_default();
    init_state.phone_number = req.phone_number.clone().unwrap_or_default();
    init_state.contact_name = req.contact_name.clone().unwrap_or_default();
    let target_audio_identity = req
        .target_audio_identity
        .clone()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let session_state = Arc::new(Mutex::new(init_state));
    let active_turn_cancel: Arc<Mutex<Option<(String, CancellationToken)>>> =
        Arc::new(Mutex::new(None));
    let speech_end_notify = Arc::new(Notify::new());
    let last_activity = Arc::new(Mutex::new(Instant::now()));

    // Channel for triggering assistant turns (from Sherpa ASR, client text_turn, or PSTN opening).
    let (turn_tx, turn_rx) = mpsc::channel::<TurnTrigger>(16);

    let turn_task = spawn_turn_executor(TurnExecutorDeps {
        room_name: room_name.clone(),
        engine: engine.clone(),
        signaling: signaling.clone(),
        playback: playback.clone(),
        session_state: session_state.clone(),
        active_turn_cancel: active_turn_cancel.clone(),
        last_activity: last_activity.clone(),
        user_jwt: req.user_jwt.clone(),
        turn_rx,
        session_cancel: session_cancel.clone(),
    });

    let mut saw_remote_participant = !room.remote_participants().is_empty();
    let mut saw_target_participant = target_audio_identity.as_ref().is_some_and(|tid| {
        room.remote_participants()
            .values()
            .any(|p| p.identity().as_str() == tid.as_str())
    });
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
                if target_audio_identity
                    .as_ref()
                    .is_some_and(|tid| p.identity().as_str() == tid.as_str())
                {
                    saw_target_participant = true;
                }
                touch_activity(&last_activity);
                eprintln!(
                    "[voice-media] room={} participant connected: {}",
                    room_name,
                    p.identity()
                );
            }
            RoomEvent::ParticipantActive(p) => {
                saw_remote_participant = true;
                if target_audio_identity
                    .as_ref()
                    .is_some_and(|tid| p.identity().as_str() == tid.as_str())
                {
                    saw_target_participant = true;
                }
                touch_activity(&last_activity);
                eprintln!(
                    "[voice-media] room={} participant active: {}",
                    room_name,
                    p.identity()
                );
            }
            RoomEvent::ParticipantDisconnected(p) => {
                eprintln!(
                    "[voice-media] room={} participant disconnected: {}",
                    room_name,
                    p.identity()
                );
                if let Some(ref tid) = target_audio_identity {
                    if saw_target_participant && p.identity().as_str() == tid.as_str() {
                        if let Ok(mut st) = session_state.lock() {
                            st.pstn_gate.mark_ended();
                        }
                        playback.clear_and_resume();
                        if let Ok(mut g) = active_turn_cancel.lock() {
                            if let Some((_, tok)) = g.take() {
                                tok.cancel();
                            }
                        }
                        break;
                    }
                }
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
                if let Some(ref tid) = target_audio_identity {
                    if participant.identity().as_str() != tid.as_str() {
                        eprintln!(
                            "[voice-media] room={} ignoring non-target audio track from {} (target={})",
                            room_name,
                            participant.identity(),
                            tid
                        );
                        continue;
                    }
                }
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
                    req.session_id.clone(),
                    audio_stream,
                    engine.cfg.asr_factory.clone(),
                    engine.turn_detector.clone(),
                    engine.llm_client.clone(),
                    req.user_jwt.clone(),
                    signaling.clone(),
                    playback.clone(),
                    session_state.clone(),
                    active_turn_cancel.clone(),
                    turn_tx.clone(),
                    speech_end_notify.clone(),
                    last_activity.clone(),
                    uplink_cancel,
                );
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
                        &session_cancel,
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
