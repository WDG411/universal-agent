//! Industrial-grade LiveKit WebRTC full-duplex voice media engine.
//!
//! Connects directly to local LiveKit SFU (`ws://127.0.0.1:7880`) via the official
//! `livekit` Rust SDK (`libwebrtc`), subscribes to the user's microphone track at 16kHz,
//! runs in-process streaming Zipformer ASR + acoustic VAD + two-stage barge-in,
//! streams LLM responses from `gateway-server` (`/api/chat/stream`), and pipelines
//! clause-level 24kHz PCM from `cosyvoice-tts` directly into a published WebRTC audio track.

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use livekit::options::TrackPublishOptions;
use livekit::prelude::*;
use livekit::webrtc::audio_frame::AudioFrame;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use livekit::webrtc::prelude::{AudioSourceOptions, RtcAudioSource};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::asr_pipeline::{AsrMode, AsrPipelineFactory};
use crate::audio::{compute_rms, FadeEnvelope, DEFAULT_FRAME_SAMPLES_24K, OUTPUT_SAMPLE_RATE_HZ};
use crate::signaling::{SignalingPayload, VoiceSignalingEvent};
use crate::turn::{BargeInAction, BargeInController, TurnConfig};

#[derive(Debug, Clone, Deserialize)]
pub struct JoinSessionRequest {
    pub session_id: String,
    pub room_name: String,
    pub livekit_url: String,
    pub agent_token: String,
    pub user_jwt: String,
    #[serde(default)]
    pub conversation_id: String,
    #[serde(default)]
    pub voice_id: String,
    #[serde(default = "default_speed")]
    pub speed: f32,
    #[serde(default)]
    pub asr_mode: String,
}

fn default_speed() -> f32 {
    1.0
}

#[derive(Debug, Clone, Deserialize)]
pub struct LeaveSessionRequest {
    pub room_name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct JoinSessionResponse {
    pub status: &'static str,
    pub session_id: String,
    pub room_name: String,
    pub asr_ready: bool,
}

/// Shared runtime configuration for all active voice sessions.
#[derive(Clone)]
pub struct VoiceEngineConfig {
    pub gateway_base_url: String,
    pub cosyvoice_base_url: String,
    pub app_secret_key: String,
    pub asr_factory: AsrPipelineFactory,
}

/// Registry of active LiveKit voice rooms.
#[derive(Clone)]
pub struct VoiceEngine {
    cfg: VoiceEngineConfig,
    http: reqwest::Client,
    sessions: Arc<Mutex<HashMap<String, CancellationToken>>>,
}

impl VoiceEngine {
    pub fn new(cfg: VoiceEngineConfig) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .expect("reqwest client");
        Self {
            cfg,
            http,
            sessions: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn asr_ready(&self) -> bool {
        self.cfg.asr_factory.is_any_asr_ready()
    }

    pub fn asr_factory(&self) -> &AsrPipelineFactory {
        &self.cfg.asr_factory
    }

    pub fn active_sessions(&self) -> usize {
        self.sessions.lock().map(|m| m.len()).unwrap_or(0)
    }

    pub fn spawn_session(&self, req: JoinSessionRequest) -> JoinSessionResponse {
        let room_name = req.room_name.clone();
        let session_id = req.session_id.clone();
        let cancel = CancellationToken::new();

        {
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(prev) = guard.insert(room_name.clone(), cancel.clone()) {
                prev.cancel();
            }
        }

        let engine = self.clone();
        tokio::spawn(async move {
            let room_key = req.room_name.clone();
            if let Err(err) = engine.run_room_session(req, cancel.clone()).await {
                eprintln!("[voice-media] room={} session error: {}", room_key, err);
            } else {
                eprintln!("[voice-media] room={} session closed cleanly", room_key);
            }
            let mut guard = engine.sessions.lock().unwrap_or_else(|e| e.into_inner());
            guard.retain(|k, v| !(k == &room_key && v.is_cancelled()));
        });

        JoinSessionResponse {
            status: "joining",
            session_id,
            room_name,
            asr_ready: self.asr_ready(),
        }
    }

    pub fn leave_session(&self, room_name: &str) -> bool {
        let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tok) = guard.remove(room_name) {
            tok.cancel();
            true
        } else {
            false
        }
    }

    async fn run_room_session(
        &self,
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

        let playback = Arc::new(PlaybackBuffer::new());
        let pacer_handle = spawn_audio_pacer(audio_source, playback.clone(), session_cancel.clone());

        let seq = Arc::new(AtomicU64::new(1));
        let turn_counter = Arc::new(AtomicU64::new(1));
        let initial_asr_mode = if req.asr_mode.trim().is_empty() {
            None
        } else {
            Some(AsrMode::parse(&req.asr_mode))
        };
        let session_state = Arc::new(Mutex::new(MutableSessionState {
            thread_id: req.conversation_id.clone(),
            voice_id: normalize_voice_id(&req.voice_id),
            speed: req.speed.clamp(0.5, 2.0),
            asr_mode: initial_asr_mode,
            models: serde_json::Map::new(),
            client_asr_active: false,
            last_turn_text: String::new(),
            last_turn_at: Instant::now() - Duration::from_secs(60),
        }));
        let active_turn_cancel: Arc<Mutex<Option<(String, CancellationToken)>>> =
            Arc::new(Mutex::new(None));

        // Channel for triggering assistant turns (from either Sherpa ASR or client text_turn).
        let (turn_tx, mut turn_rx) = mpsc::channel::<(String, bool)>(16);

        // Turn executor task: guarantees strictly serialized turns with instant barge-in cancellation.
        let turn_engine = self.clone();
        let turn_room = room.clone();
        let turn_seq = seq.clone();
        let turn_playback = playback.clone();
        let turn_state = session_state.clone();
        let turn_active = active_turn_cancel.clone();
        let turn_user_jwt = req.user_jwt.clone();
        let turn_session_cancel = session_cancel.clone();
        let turn_task = tokio::spawn(async move {
            while let Some((user_text, from_client_text_turn)) = tokio::select! {
                _ = turn_session_cancel.cancelled() => None,
                item = turn_rx.recv() => item,
            } {
                let cleaned = user_text.trim().to_string();
                if cleaned.is_empty() {
                    continue;
                }
                // Deduplicate if both client on-device ASR and server ASR fire for the same utterance.
                {
                    let mut st = turn_state.lock().unwrap_or_else(|e| e.into_inner());
                    if from_client_text_turn {
                        st.client_asr_active = true;
                    }
                    if st.last_turn_text == cleaned
                        && st.last_turn_at.elapsed() < Duration::from_secs(3)
                    {
                        continue;
                    }
                    st.last_turn_text = cleaned.clone();
                    st.last_turn_at = Instant::now();
                }

                // Cancel any previous in-flight turn cleanly.
                let turn_id = format!("t-{}", turn_counter.fetch_add(1, Ordering::Relaxed));
                let this_cancel = turn_session_cancel.child_token();
                {
                    let mut guard = turn_active.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some((_, prev)) = guard.replace((turn_id.clone(), this_cancel.clone())) {
                        prev.cancel();
                    }
                }
                turn_playback.clear_and_resume();

                let (thread_id, voice_id, speed, models) = {
                    let st = turn_state.lock().unwrap_or_else(|e| e.into_inner());
                    (
                        st.thread_id.clone(),
                        st.voice_id.clone(),
                        st.speed,
                        st.models.clone(),
                    )
                };

                let eng = turn_engine.clone();
                let r = turn_room.clone();
                let s = turn_seq.clone();
                let pb = turn_playback.clone();
                let jwt = turn_user_jwt.clone();
                let tid = turn_id.clone();
                let cancel_for_task = this_cancel.clone();
                tokio::spawn(async move {
                    if let Err(err) = eng
                        .execute_voice_turn(
                            r.clone(),
                            s.clone(),
                            pb,
                            tid.clone(),
                            cleaned,
                            thread_id,
                            voice_id,
                            speed,
                            models,
                            jwt,
                            cancel_for_task,
                        )
                        .await
                    {
                        if !this_cancel.is_cancelled() {
                            eprintln!("[voice-media] turn={} failed: {}", tid, err);
                            send_signaling(
                                &r,
                                &s,
                                SignalingPayload::Error {
                                    code: "VOICE_TURN_ERROR".to_string(),
                                    message: err,
                                },
                            )
                            .await;
                        }
                    }
                });
            }
        });

        // If a remote participant is already in the room, greet with session_ready.
        if !room.remote_participants().is_empty() {
            send_signaling(
                &room,
                &seq,
                SignalingPayload::SessionReady {
                    session_id: req.session_id.clone(),
                    output_sample_rate: OUTPUT_SAMPLE_RATE_HZ,
                },
            )
            .await;
        }

        let mut idle_deadline = Instant::now() + Duration::from_secs(600);
        let mut saw_remote_participant = !room.remote_participants().is_empty();

        // Main LiveKit event loop
        loop {
            let sleep_dur = idle_deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_secs(5));

            let ev = tokio::select! {
                _ = session_cancel.cancelled() => break,
                _ = tokio::time::sleep(sleep_dur) => {
                    if Instant::now() >= idle_deadline {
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
                    idle_deadline = Instant::now() + Duration::from_secs(600);
                    eprintln!(
                        "[voice-media] room={} participant connected: {}",
                        room_name,
                        p.identity()
                    );
                }
                RoomEvent::ParticipantActive(p) => {
                    saw_remote_participant = true;
                    idle_deadline = Instant::now() + Duration::from_secs(600);
                    eprintln!(
                        "[voice-media] room={} participant active: {}",
                        room_name,
                        p.identity()
                    );
                    send_signaling(
                        &room,
                        &seq,
                        SignalingPayload::SessionReady {
                            session_id: req.session_id.clone(),
                            output_sample_rate: OUTPUT_SAMPLE_RATE_HZ,
                        },
                    )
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
                    eprintln!(
                        "[voice-media] room={} subscribed audio track from {}",
                        room_name,
                        participant.identity()
                    );
                    let audio_stream =
                        NativeAudioStream::new(remote_audio.rtc_track(), 16_000, 1);
                    spawn_uplink_audio_pipeline(
                        room_name.clone(),
                        audio_stream,
                        self.cfg.asr_factory.clone(),
                        room.clone(),
                        seq.clone(),
                        playback.clone(),
                        session_state.clone(),
                        active_turn_cancel.clone(),
                        turn_tx.clone(),
                        session_cancel.clone(),
                    );
                }
                RoomEvent::DataReceived { payload, .. } => {
                    idle_deadline = Instant::now() + Duration::from_secs(600);
                    if let Ok(raw) = std::str::from_utf8(&payload) {
                        handle_client_control_frame(
                            raw,
                            &req.session_id,
                            &room,
                            &seq,
                            &playback,
                            &session_state,
                            &active_turn_cancel,
                            &turn_tx,
                        )
                        .await;
                    }
                }
                _ => {}
            }
        }

        session_cancel.cancel();
        let _ = room.close().await;
        pacer_handle.abort();
        turn_task.abort();
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_voice_turn(
        &self,
        room: Arc<Room>,
        seq: Arc<AtomicU64>,
        playback: Arc<PlaybackBuffer>,
        turn_id: String,
        user_text: String,
        thread_id: String,
        voice_id: String,
        speed: f32,
        models: serde_json::Map<String, serde_json::Value>,
        user_jwt: String,
        cancel: CancellationToken,
    ) -> Result<(), String> {
        let turn_start = Instant::now();
        let first_audio_ms = Arc::new(AtomicU64::new(0));
        eprintln!(
            "[voice-media] turn={} start thread={} voice={} text={:?}",
            turn_id, thread_id, voice_id, user_text
        );

        // Clause-level TTS worker channel: LLM streams text -> clauses -> TTS -> 24kHz PCM pacer.
        let (clause_tx, mut clause_rx) = mpsc::channel::<String>(32);

        let tts_http = self.http.clone();
        let tts_base = self.cfg.cosyvoice_base_url.clone();
        let tts_secret = self.cfg.app_secret_key.clone();
        let tts_voice = voice_id.clone();
        let tts_playback = playback.clone();
        let tts_cancel = cancel.clone();
        let tts_ttfa = first_audio_ms.clone();
        let tts_turn_id = turn_id.clone();

        let tts_task = tokio::spawn(async move {
            while let Some(clause) = tokio::select! {
                _ = tts_cancel.cancelled() => None,
                c = clause_rx.recv() => c,
            } {
                let spoken = clean_text_for_tts(&clause);
                if spoken.is_empty() {
                    continue;
                }
                if let Err(err) = stream_tts_clause(
                    &tts_http,
                    &tts_base,
                    &tts_secret,
                    &tts_voice,
                    speed,
                    &spoken,
                    &tts_playback,
                    &tts_cancel,
                    turn_start,
                    &tts_ttfa,
                )
                .await
                {
                    if !tts_cancel.is_cancelled() {
                        eprintln!(
                            "[voice-media] turn={} tts clause failed: {}",
                            tts_turn_id, err
                        );
                    }
                    break;
                }
            }
        });

        // Stream LLM response from gateway-server `/api/chat/stream`.
        let chat_url = format!("{}/api/chat/stream", self.cfg.gateway_base_url.trim_end_matches('/'));
        let mut body = serde_json::Map::new();
        body.insert("thread_id".to_string(), serde_json::Value::String(thread_id));
        body.insert("content".to_string(), serde_json::Value::String(user_text));
        if !models.is_empty() {
            body.insert("models".to_string(), serde_json::Value::Object(models));
        }

        let resp = tokio::select! {
            _ = cancel.cancelled() => return Ok(()),
            r = self.http
                .post(&chat_url)
                .header("Authorization", format!("Bearer {}", user_jwt))
                .json(&serde_json::Value::Object(body))
                .send() => r.map_err(|e| format!("gateway chat request failed: {}", e))?,
        };

        if !resp.status().is_success() {
            let status = resp.status();
            let err_body = resp.text().await.unwrap_or_default();
            return Err(format!("gateway chat HTTP {}: {}", status, err_body));
        }

        let mut sse_stream = resp.bytes_stream();
        let mut line_buf = String::new();
        let mut cur_event = String::new();
        let mut clause_buf = String::new();
        let mut first_clause_sent = false;

        while let Some(chunk_res) = tokio::select! {
            _ = cancel.cancelled() => None,
            c = sse_stream.next() => c,
        } {
            let bytes = chunk_res.map_err(|e| format!("chat stream read error: {}", e))?;
            line_buf.push_str(&String::from_utf8_lossy(&bytes));

            while let Some(nl_pos) = line_buf.find('\n') {
                let raw_line = line_buf[..nl_pos].trim_end_matches('\r').to_string();
                line_buf.drain(..=nl_pos);

                if raw_line.is_empty() {
                    cur_event.clear();
                    continue;
                }
                if let Some(ev_name) = raw_line.strip_prefix("event:") {
                    cur_event = ev_name.trim().to_string();
                    continue;
                }
                if let Some(data_str) = raw_line.strip_prefix("data:") {
                    let data_str = data_str.trim();
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(data_str) {
                        let ev_type = val
                            .get("type")
                            .and_then(|v| v.as_str())
                            .unwrap_or(cur_event.as_str());
                        if ev_type == "delta" {
                            if let Some(delta) = val.get("text").and_then(|v| v.as_str()) {
                                if !delta.is_empty() {
                                    send_signaling(
                                        &room,
                                        &seq,
                                        SignalingPayload::AssistantToken {
                                            turn_id: turn_id.clone(),
                                            text: delta.to_string(),
                                        },
                                    )
                                    .await;

                                    clause_buf.push_str(delta);
                                    while let Some(clause) =
                                        pop_ready_clause(&mut clause_buf, !first_clause_sent)
                                    {
                                        first_clause_sent = true;
                                        if clause_tx.send(clause).await.is_err() {
                                            break;
                                        }
                                    }
                                }
                            }
                        } else if ev_type == "error" {
                            let msg = val
                                .get("message")
                                .and_then(|v| v.as_str())
                                .unwrap_or("模型回复异常")
                                .to_string();
                            return Err(msg);
                        }
                    }
                }
            }
        }

        if !cancel.is_cancelled() && !clause_buf.trim().is_empty() {
            let _ = clause_tx.send(clause_buf.trim().to_string()).await;
        }
        drop(clause_tx);

        // Wait for TTS synthesis to finish enqueueing all audio frames.
        let _ = tts_task.await;

        // Wait for audio pacer to finish playing out buffered samples (unless cancelled).
        while !cancel.is_cancelled() && playback.pending_samples() > 0 {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_millis(25)) => {}
            }
        }

        if !cancel.is_cancelled() {
            let ttfa_ms = first_audio_ms.load(Ordering::Relaxed) as u32;
            let e2e_ms = turn_start.elapsed().as_millis() as u32;
            eprintln!(
                "[voice-media] turn={} done ttfa_ms={} e2e_ms={}",
                turn_id, ttfa_ms, e2e_ms
            );
            send_signaling(
                &room,
                &seq,
                SignalingPayload::TurnDone {
                    turn_id,
                    ttfa_ms,
                    e2e_ms,
                },
            )
            .await;
        }
        Ok(())
    }
}

struct MutableSessionState {
    thread_id: String,
    voice_id: String,
    speed: f32,
    asr_mode: Option<AsrMode>,
    models: serde_json::Map<String, serde_json::Value>,
    client_asr_active: bool,
    last_turn_text: String,
    last_turn_at: Instant,
}

struct PlaybackInner {
    samples: VecDeque<i16>,
    soft_paused: bool,
    fade: FadeEnvelope,
}

struct PlaybackBuffer {
    inner: Mutex<PlaybackInner>,
    is_speaking: AtomicBool,
}

impl PlaybackBuffer {
    fn new() -> Self {
        Self {
            inner: Mutex::new(PlaybackInner {
                samples: VecDeque::with_capacity(OUTPUT_SAMPLE_RATE_HZ as usize * 8),
                soft_paused: false,
                fade: FadeEnvelope::default_output_24k(),
            }),
            is_speaking: AtomicBool::new(false),
        }
    }

    fn push_pcm24k(&self, pcm: &[i16]) {
        if pcm.is_empty() {
            return;
        }
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.samples.extend(pcm.iter().copied());
        self.is_speaking.store(true, Ordering::Relaxed);
    }

    fn pending_samples(&self) -> usize {
        self.inner
            .lock()
            .map(|g| g.samples.len())
            .unwrap_or(0)
    }

    fn is_speaking(&self) -> bool {
        self.is_speaking.load(Ordering::Relaxed)
    }

    fn soft_pause(&self, fade_out_ms: u32) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.soft_paused = true;
        g.fade.trigger_fade_out(fade_out_ms);
    }

    fn resume(&self) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.soft_paused = false;
        g.fade.reset_normal();
    }

    fn clear_and_resume(&self) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.samples.clear();
        g.soft_paused = false;
        g.fade.reset_normal();
        self.is_speaking.store(false, Ordering::Relaxed);
    }

    fn pop_frame_20ms(&self, out: &mut [i16]) -> bool {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.samples.is_empty() {
            self.is_speaking.store(false, Ordering::Relaxed);
            return false;
        }
        if g.soft_paused && matches!(g.fade.state(), crate::audio::EnvelopeState::Muted) {
            return false;
        }
        let n = out.len().min(g.samples.len());
        for s in out.iter_mut().take(n) {
            *s = g.samples.pop_front().unwrap_or(0);
        }
        for s in out.iter_mut().skip(n) {
            *s = 0;
        }
        g.fade.apply_in_place(out);
        if g.samples.is_empty() {
            self.is_speaking.store(false, Ordering::Relaxed);
        }
        true
    }
}

fn spawn_audio_pacer(
    source: NativeAudioSource,
    playback: Arc<PlaybackBuffer>,
    cancel: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(20));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut buf = vec![0i16; DEFAULT_FRAME_SAMPLES_24K];
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = interval.tick() => {
                    if playback.pop_frame_20ms(&mut buf) {
                        let frame = AudioFrame {
                            data: Cow::Borrowed(&buf),
                            sample_rate: OUTPUT_SAMPLE_RATE_HZ,
                            num_channels: 1,
                            samples_per_channel: DEFAULT_FRAME_SAMPLES_24K as u32,
                        };
                        let _ = source.capture_frame(&frame).await;
                    }
                }
            }
        }
    })
}

#[allow(clippy::too_many_arguments)]
fn spawn_uplink_audio_pipeline(
    room_name: String,
    mut stream: NativeAudioStream,
    asr_factory: AsrPipelineFactory,
    room: Arc<Room>,
    seq: Arc<AtomicU64>,
    playback: Arc<PlaybackBuffer>,
    session_state: Arc<Mutex<MutableSessionState>>,
    active_turn_cancel: Arc<Mutex<Option<(String, CancellationToken)>>>,
    turn_tx: mpsc::Sender<(String, bool)>,
    cancel: CancellationToken,
) {
    tokio::spawn(async move {
        let requested_mode = session_state.lock().ok().and_then(|st| st.asr_mode);
        let mut pipeline = asr_factory.create_session(requested_mode);
        eprintln!(
            "[voice-media] room={} uplink ASR pipeline active (mode={}, vad={}, zipformer={}, sensevoice={})",
            room_name,
            pipeline.mode().as_str(),
            asr_factory.vad_name(),
            asr_factory.zipformer_ready(),
            asr_factory.sensevoice_ready(),
        );

        let mut barge_in = BargeInController::new(TurnConfig::default());
        let mut last_vad_emit = Instant::now();
        let mut active_asr_turn_seq: u64 = 1;

        while let Some(frame) = tokio::select! {
            _ = cancel.cancelled() => None,
            f = stream.next() => f,
        } {
            let pcm: &[i16] = frame.data.as_ref();
            if pcm.is_empty() {
                continue;
            }
            let frame_ms = ((pcm.len() as u64 * 1000) / 16_000).max(10) as u32;
            let rms = compute_rms(pcm);

            let client_asr = session_state
                .lock()
                .map(|s| s.client_asr_active)
                .unwrap_or(false);

            // Run decoupled Silero VAD v5 + Zipformer / SenseVoice pipeline.
            let pipe_res = pipeline.push_frame(pcm, frame_ms);
            let speaking = pipe_res.is_speech;
            let asr_token_confirmed = pipe_res.partial.as_deref().is_some_and(|t| !t.trim().is_empty());

            // Emit throttled VAD state (~10Hz) for client UI waveform/orb animation.
            if last_vad_emit.elapsed() >= Duration::from_millis(100) {
                last_vad_emit = Instant::now();
                send_signaling(
                    &room,
                    &seq,
                    SignalingPayload::VadState {
                        speaking,
                        amplitude: (rms / 8000.0).clamp(0.0, 1.0),
                        turn_complete_prob: if speaking { 0.0 } else { 1.0 },
                    },
                )
                .await;
            }

            // Two-stage barge-in handling when assistant is currently speaking.
            let assistant_speaking = playback.is_speaking();
            if assistant_speaking {
                barge_in.start_speaking();
            } else {
                barge_in.finish_speaking();
            }
            match barge_in.on_frame(frame_ms, speaking, asr_token_confirmed) {
                BargeInAction::SoftPause { fade_out_ms } => {
                    playback.soft_pause(fade_out_ms);
                    let tid = active_turn_cancel
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().map(|(id, _)| id.clone()))
                        .unwrap_or_default();
                    send_signaling(
                        &room,
                        &seq,
                        SignalingPayload::SoftPause {
                            turn_id: tid,
                            fade_out_ms,
                        },
                    )
                    .await;
                }
                BargeInAction::HardCancel => {
                    playback.clear_and_resume();
                    let tid = {
                        let mut g = active_turn_cancel.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some((id, tok)) = g.take() {
                            tok.cancel();
                            id
                        } else {
                            String::new()
                        }
                    };
                    send_signaling(
                        &room,
                        &seq,
                        SignalingPayload::HardCancel {
                            turn_id: tid,
                            reason: "user_barge_in".to_string(),
                        },
                    )
                    .await;
                }
                BargeInAction::ResumePlayback => {
                    playback.resume();
                    let tid = active_turn_cancel
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().map(|(id, _)| id.clone()))
                        .unwrap_or_default();
                    send_signaling(
                        &room,
                        &seq,
                        SignalingPayload::ResumePlayback { turn_id: tid },
                    )
                    .await;
                }
                BargeInAction::None => {}
            }

            // Skip server ASR dispatch if client explicitly drives turns via `text_turn`.
            if client_asr {
                continue;
            }

            if let Some(partial_text) = pipe_res.partial {
                let tid = format!("asr-{}", active_asr_turn_seq);
                send_signaling(
                    &room,
                    &seq,
                    SignalingPayload::TranscriptPartial {
                        turn_id: tid,
                        text: partial_text,
                    },
                )
                .await;
            }

            if let Some(utt) = pipe_res.final_utterance {
                let tid = format!("asr-{}", active_asr_turn_seq);
                active_asr_turn_seq += 1;
                eprintln!(
                    "[voice-media] room={} ASR final [engine={} lang={} emotion={}]: {:?}",
                    room_name, utt.engine, utt.lang, utt.emotion, utt.text
                );
                send_signaling(
                    &room,
                    &seq,
                    SignalingPayload::TranscriptFinal {
                        turn_id: tid,
                        text: utt.text.clone(),
                    },
                )
                .await;
                let _ = turn_tx.send((utt.text, false)).await;
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
async fn handle_client_control_frame(
    raw: &str,
    session_id: &str,
    room: &Arc<Room>,
    seq: &Arc<AtomicU64>,
    playback: &Arc<PlaybackBuffer>,
    session_state: &Arc<Mutex<MutableSessionState>>,
    active_turn_cancel: &Arc<Mutex<Option<(String, CancellationToken)>>>,
    turn_tx: &mpsc::Sender<(String, bool)>,
) {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return;
    };
    let msg_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
    match msg_type {
        "session_start" => {
            {
                let mut st = session_state.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(tid) = val.get("thread_id").and_then(|v| v.as_str()) {
                    if !tid.trim().is_empty() {
                        st.thread_id = tid.trim().to_string();
                    }
                }
                if let Some(sys_v) = val.get("system_model_id").and_then(|v| v.as_str()) {
                    if !sys_v.trim().is_empty() {
                        st.voice_id = normalize_voice_id(sys_v);
                    }
                } else if let Some(v) = val.get("voice_id").and_then(|v| v.as_str()) {
                    if !v.trim().is_empty() {
                        st.voice_id = normalize_voice_id(v);
                    }
                }
                if let Some(spd) = val.get("speed").and_then(|v| v.as_f64()) {
                    st.speed = (spd as f32).clamp(0.5, 2.0);
                }
                if let Some(m) = val.get("asr_mode").and_then(|v| v.as_str()) {
                    if !m.trim().is_empty() {
                        st.asr_mode = Some(AsrMode::parse(m));
                    }
                }
                if let Some(obj) = val.get("models").and_then(|v| v.as_object()) {
                    st.models = obj.clone();
                }
            }
            send_signaling(
                room,
                seq,
                SignalingPayload::SessionReady {
                    session_id: session_id.to_string(),
                    output_sample_rate: OUTPUT_SAMPLE_RATE_HZ,
                },
            )
            .await;
        }
        "text_turn" => {
            if let Some(text) = val.get("text").and_then(|v| v.as_str()) {
                let cleaned = text.trim().to_string();
                if !cleaned.is_empty() {
                    let _ = turn_tx.send((cleaned, true)).await;
                }
            }
        }
        "interrupt" => {
            playback.clear_and_resume();
            let tid = {
                let mut g = active_turn_cancel.lock().unwrap_or_else(|e| e.into_inner());
                if let Some((id, tok)) = g.take() {
                    tok.cancel();
                    id
                } else {
                    String::new()
                }
            };
            send_signaling(
                room,
                seq,
                SignalingPayload::HardCancel {
                    turn_id: tid,
                    reason: "client_interrupt".to_string(),
                },
            )
            .await;
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
async fn stream_tts_clause(
    http: &reqwest::Client,
    cosyvoice_base: &str,
    app_secret: &str,
    voice_id: &str,
    speed: f32,
    text: &str,
    playback: &Arc<PlaybackBuffer>,
    cancel: &CancellationToken,
    turn_start: Instant,
    first_audio_ms: &Arc<AtomicU64>,
) -> Result<(), String> {
    let is_edge = voice_id.starts_with("zh-") || voice_id.starts_with("local:edge-tts:");
    let spk = voice_id
        .strip_prefix("local:cosyvoice2:")
        .or_else(|| voice_id.strip_prefix("local:edge-tts:"))
        .unwrap_or(voice_id);
    let spk = if spk.is_empty() { "my_voice" } else { spk };
    let fmt = if is_edge { "mp3" } else { "pcm" };

    let url = format!("{}/tts", cosyvoice_base.trim_end_matches('/'));
    let payload = serde_json::json!({
        "text": text,
        "voice": spk,
        "format": fmt,
        "speed": speed,
    });

    let mut req = http.post(&url).json(&payload);
    if !app_secret.is_empty() {
        req = req.header("Authorization", format!("Bearer {}", app_secret));
    }

    let resp = tokio::select! {
        _ = cancel.cancelled() => return Ok(()),
        r = req.send() => r.map_err(|e| format!("TTS request failed: {}", e))?,
    };
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("TTS HTTP {}: {}", status, body));
    }

    if is_edge {
        // Edge-TTS returns MP3; decode to 24kHz mono s16le via ffmpeg if present.
        let mp3_bytes = tokio::select! {
            _ = cancel.cancelled() => return Ok(()),
            b = resp.bytes() => b.map_err(|e| format!("Edge TTS read error: {}", e))?,
        };
        let pcm_bytes = decode_mp3_to_pcm24k(&mp3_bytes).await?;
        let samples = bytes_to_i16_le(&pcm_bytes);
        if !samples.is_empty() {
            let _ = first_audio_ms.compare_exchange(
                0,
                turn_start.elapsed().as_millis() as u64,
                Ordering::Relaxed,
                Ordering::Relaxed,
            );
            playback.push_pcm24k(&samples);
        }
        return Ok(());
    }

    // CosyVoice2 native 24kHz s16le PCM streaming — push every chunk live into WebRTC pacer.
    let mut byte_stream = resp.bytes_stream();
    let mut carry: Option<u8> = None;

    while let Some(chunk_res) = tokio::select! {
        _ = cancel.cancelled() => None,
        c = byte_stream.next() => c,
    } {
        let chunk = chunk_res.map_err(|e| format!("CosyVoice2 stream error: {}", e))?;
        if chunk.is_empty() {
            continue;
        }
        let mut samples = Vec::with_capacity((chunk.len() + 1) / 2);
        let mut idx = 0usize;
        if let Some(prev) = carry.take() {
            samples.push(i16::from_le_bytes([prev, chunk[0]]));
            idx = 1;
        }
        while idx + 1 < chunk.len() {
            samples.push(i16::from_le_bytes([chunk[idx], chunk[idx + 1]]));
            idx += 2;
        }
        if idx < chunk.len() {
            carry = Some(chunk[idx]);
        }
        if !samples.is_empty() {
            let _ = first_audio_ms.compare_exchange(
                0,
                turn_start.elapsed().as_millis() as u64,
                Ordering::Relaxed,
                Ordering::Relaxed,
            );
            playback.push_pcm24k(&samples);
        }
    }
    Ok(())
}

async fn decode_mp3_to_pcm24k(mp3: &[u8]) -> Result<Vec<u8>, String> {
    let mut child = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            "pipe:0",
            "-f",
            "s16le",
            "-ar",
            "24000",
            "-ac",
            "1",
            "pipe:1",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("ffmpeg spawn failed: {}", e))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(mp3)
            .await
            .map_err(|e| format!("ffmpeg stdin error: {}", e))?;
    }
    let output = child
        .wait_with_output()
        .await
        .map_err(|e| format!("ffmpeg wait failed: {}", e))?;
    if !output.status.success() {
        return Err(format!(
            "ffmpeg decode failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(output.stdout)
}

fn bytes_to_i16_le(bytes: &[u8]) -> Vec<i16> {
    bytes
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect()
}

fn normalize_voice_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "local:cosyvoice2:my_voice".to_string()
    } else {
        trimmed.to_string()
    }
}

fn pop_ready_clause(buf: &mut String, is_first: bool) -> Option<String> {
    let min_chars = if is_first { 6 } else { 14 };
    let max_chars = if is_first { 24 } else { 42 };
    let mut char_count = 0usize;
    let mut split_byte = None;

    for (idx, ch) in buf.char_indices() {
        char_count += 1;
        let is_hard_punct = matches!(ch, '。' | '！' | '？' | '；' | '\n' | '!' | '?');
        let is_soft_punct = matches!(ch, '，' | '、' | ',' | ':' | '：' | ';');
        if is_hard_punct && char_count >= 2 {
            split_byte = Some(idx + ch.len_utf8());
            break;
        }
        if is_soft_punct && char_count >= min_chars {
            split_byte = Some(idx + ch.len_utf8());
            break;
        }
        if char_count >= max_chars {
            split_byte = Some(idx + ch.len_utf8());
            break;
        }
    }

    let end = split_byte?;
    let clause = buf[..end].trim().to_string();
    buf.drain(..end);
    if clause.is_empty() {
        None
    } else {
        Some(clause)
    }
}

fn clean_text_for_tts(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(ch, '*' | '`' | '#' | '~' | '>' | '|') {
            continue;
        }
        out.push(ch);
    }
    out.trim().to_string()
}

async fn send_signaling(room: &Arc<Room>, seq: &Arc<AtomicU64>, payload: SignalingPayload) {
    let s = seq.fetch_add(1, Ordering::Relaxed);
    let ts_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let json = VoiceSignalingEvent::new(s, ts_ms as i64, payload).to_json();
    let packet = DataPacket {
        payload: json.into_bytes(),
        reliable: true,
        destination_identities: Vec::new(),
        topic: None,
    };
    let _ = room.local_participant().publish_data(packet).await;
}
