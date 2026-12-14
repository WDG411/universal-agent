//! Industrial-grade LiveKit WebRTC full-duplex voice media engine.
//!
//! Orchestrates LiveKit SFU room lifecycle, 16kHz uplink audio ingestion
//! (`Silero VAD v5` + `Zipformer` / `SenseVoiceSmall` + two-stage barge-in),
//! serialized assistant turn execution (`GatewayLlmClient` -> `TtsClient`),
//! and 24kHz WebRTC audio playout (`PlaybackBuffer` + 20ms pacer).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use livekit::options::TrackPublishOptions;
use livekit::prelude::*;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use livekit::webrtc::prelude::{AudioSourceOptions, RtcAudioSource};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

use crate::asr_pipeline::{AsrMode, AsrPipelineFactory, FinalUtterance};
use crate::audio::{compute_rms, OUTPUT_SAMPLE_RATE_HZ};
use crate::greeting::{is_pure_greeting, GreetingCache};
use crate::llm_client::{ChatTurnRequest, GatewayLlmClient};
use crate::playback::{spawn_audio_pacer, PlaybackBuffer};
use crate::rtc_control::{handle_client_control_frame, MutableSessionState};
use crate::signaling::{SignalingPayload, VoiceSignalingEvent};
use crate::tts_client::{clean_text_for_tts, TtsClient};
use crate::turn::{BargeInAction, BargeInController, TurnConfig};
use crate::turn_detector::{DualTurnDetectorClient, MAX_TURN_AUDIO_SAMPLES_16K};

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
    pub turn_detector_url: Option<String>,
    pub app_secret_key: String,
    pub asr_factory: AsrPipelineFactory,
}

/// Registry of active LiveKit voice rooms.
#[derive(Clone)]
pub struct VoiceEngine {
    cfg: VoiceEngineConfig,
    llm_client: GatewayLlmClient,
    tts_client: TtsClient,
    turn_detector: DualTurnDetectorClient,
    greeting_cache: GreetingCache,
    sessions: Arc<Mutex<HashMap<String, CancellationToken>>>,
    last_tts_warmup: Arc<Mutex<Option<Instant>>>,
}

impl VoiceEngine {
    pub fn new(cfg: VoiceEngineConfig) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(8)
            .tcp_keepalive(Duration::from_secs(30))
            .build()
            .expect("reqwest client");
        let llm_client = GatewayLlmClient::new(
            http.clone(),
            cfg.gateway_base_url.clone(),
            cfg.app_secret_key.clone(),
        );
        let tts_client = TtsClient::new(
            http.clone(),
            cfg.cosyvoice_base_url.clone(),
            cfg.app_secret_key.clone(),
        );
        let turn_detector = DualTurnDetectorClient::new(http, cfg.turn_detector_url.clone());
        let greeting_cache = GreetingCache::new();
        greeting_cache.spawn_prewarm(tts_client.clone());
        Self {
            cfg,
            llm_client,
            tts_client,
            turn_detector,
            greeting_cache,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            last_tts_warmup: Arc::new(Mutex::new(None)),
        }
    }

    /// Concurrently warms up the persistent upstream LLM HTTP/2 connection + prompt cache
    /// and wakes the local CosyVoice2 GPU (debounced by 15s to avoid redundant GPU work).
    fn spawn_session_warmup(
        &self,
        reason: &'static str,
        thread_id: String,
        user_jwt: String,
        voice_id: String,
        models: serde_json::Map<String, serde_json::Value>,
    ) {
        let should_warm_tts = {
            let mut guard = self.last_tts_warmup.lock().unwrap_or_else(|e| e.into_inner());
            let due = guard
                .map(|t| t.elapsed() >= Duration::from_secs(15))
                .unwrap_or(true);
            if due {
                *guard = Some(Instant::now());
            }
            due
        };
        let llm_client = self.llm_client.clone();
        let tts_client = self.tts_client.clone();
        tokio::spawn(async move {
            let llm_fut = llm_client.warmup_voice_llm(&thread_id, &user_jwt, &models);
            let tts_fut = async {
                if should_warm_tts {
                    Some(tts_client.warmup_cosyvoice(&voice_id).await)
                } else {
                    None
                }
            };
            let (llm_res, tts_res) = tokio::join!(llm_fut, tts_fut);
            let llm_summary = match llm_res {
                Ok((model, ms)) => format!("ok({} {}ms)", model, ms),
                Err(err) => format!("err({})", err),
            };
            let tts_summary = match tts_res {
                Some(Ok((spk, ms))) => format!("ok({} {}ms)", spk, ms),
                Some(Err(err)) => format!("err({})", err),
                None => "debounced".to_string(),
            };
            eprintln!(
                "[voice-media] warmup({}) done llm={} tts={}",
                reason, llm_summary, tts_summary
            );
        });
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

        // Proactively pre-warm upstream LLM HTTP/2 pool + prompt cache and CosyVoice2 GPU
        // as soon as the voice room is established so Turn 1/2 skip cold-start overhead.
        self.spawn_session_warmup(
            "room_join",
            req.conversation_id.clone(),
            req.user_jwt.clone(),
            req.voice_id.clone(),
            serde_json::Map::new(),
        );

        let playback = Arc::new(PlaybackBuffer::new());
        let pacer_handle =
            spawn_audio_pacer(audio_source, playback.clone(), session_cancel.clone());

        let seq = Arc::new(AtomicU64::new(1));
        let turn_counter = Arc::new(AtomicU64::new(1));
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
                        self.turn_detector.clone(),
                        room.clone(),
                        seq.clone(),
                        playback.clone(),
                        session_state.clone(),
                        active_turn_cancel.clone(),
                        turn_tx.clone(),
                        speech_end_notify.clone(),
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
                            &speech_end_notify,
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
        let first_llm_ms = Arc::new(AtomicU64::new(0));
        let first_audio_ms = Arc::new(AtomicU64::new(0));
        eprintln!(
            "[voice-media] turn={} start thread={} voice={} text={:?}",
            turn_id, thread_id, voice_id, user_text
        );

        // Notify clients explicitly that a new assistant turn has started so turn_id gates unlock cleanly.
        send_signaling(
            &room,
            &seq,
            SignalingPayload::TurnStart {
                turn_id: turn_id.clone(),
            },
        )
        .await;

        // First-turn pure greeting fast-path: play pre-synthesized 24kHz PCM from RAM (<10ms TTFA)
        // and persist the turn asynchronously to gateway conversation history.
        if turn_id == "t-1" && is_pure_greeting(&user_text) {
            if let Some(cached) = self.greeting_cache.pick(&voice_id, speed) {
                let ttfa_ms = turn_start.elapsed().as_millis().max(1) as u32;
                playback.push_pcm24k(&cached.pcm_24k);
                send_signaling(
                    &room,
                    &seq,
                    SignalingPayload::AssistantToken {
                        turn_id: turn_id.clone(),
                        text: cached.text.clone(),
                    },
                )
                .await;

                let commit_engine = self.clone();
                let commit_client = self.llm_client.clone();
                let commit_thread = thread_id.clone();
                let commit_jwt = user_jwt.clone();
                let commit_user = user_text.clone();
                let commit_reply = cached.text.clone();
                let commit_voice = voice_id.clone();
                let commit_models = models.clone();
                tokio::spawn(async move {
                    commit_client
                        .commit_voice_turn(
                            &commit_thread,
                            &commit_jwt,
                            Some(&commit_user),
                            &commit_reply,
                            None,
                            0,
                        )
                        .await;
                    // While the cached greeting plays, warm upstream LLM (including this
                    // committed greeting prefix in Prompt Cache) and keep CosyVoice2 GPU hot
                    // so Turn 2 starts with minimal TTFT/TTFA.
                    commit_engine.spawn_session_warmup(
                        "greeting_fast_path",
                        commit_thread,
                        commit_jwt,
                        commit_voice,
                        commit_models,
                    );
                });

                while !cancel.is_cancelled() && playback.pending_samples() > 0 {
                    tokio::select! {
                        _ = cancel.cancelled() => break,
                        _ = tokio::time::sleep(Duration::from_millis(25)) => {}
                    }
                }
                if !cancel.is_cancelled() {
                    let e2e_ms = turn_start.elapsed().as_millis() as u32;
                    eprintln!(
                        "[voice-media] turn={} GREETING_FAST_PATH done ttfa_ms={} e2e_ms={} reply={:?}",
                        turn_id, ttfa_ms, e2e_ms, cached.text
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
                return Ok(());
            }
        }

        let is_cosyvoice = matches!(
            crate::tts_client::resolve_voice_route(&voice_id),
            crate::tts_client::TtsVoiceRoute::CosyVoice2 { .. }
        );

        // Clause-level channel (used for Edge-TTS HTTP); CosyVoice2 uses native bi-streaming WS.
        let (clause_tx, mut clause_rx) = mpsc::channel::<String>(32);
        let (bistream_tx, bistream_rx) = if is_cosyvoice {
            let (tx, rx) = mpsc::channel::<String>(128);
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };

        let tts_client = self.tts_client.clone();
        let tts_voice = voice_id.clone();
        let tts_playback = playback.clone();
        let tts_cancel = cancel.clone();
        let tts_ttfa = first_audio_ms.clone();
        let tts_turn_id = turn_id.clone();

        let tts_task = tokio::spawn(async move {
            if let Some(text_rx) = bistream_rx {
                if let Err(err) = tts_client
                    .stream_bistream(
                        &tts_voice,
                        speed,
                        text_rx,
                        tts_playback.as_ref(),
                        &tts_cancel,
                        turn_start,
                        &tts_ttfa,
                    )
                    .await
                {
                    if !tts_cancel.is_cancelled() {
                        eprintln!(
                            "[voice-media] turn={} cosyvoice bistream failed: {}",
                            tts_turn_id, err
                        );
                    }
                }
                return;
            }
            while let Some(clause) = tokio::select! {
                _ = tts_cancel.cancelled() => None,
                c = clause_rx.recv() => c,
            } {
                let spoken = clean_text_for_tts(&clause);
                if spoken.is_empty() {
                    continue;
                }
                if let Err(err) = tts_client
                    .stream_clause(
                        &tts_voice,
                        speed,
                        &spoken,
                        tts_playback.as_ref(),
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

        let llm_req = ChatTurnRequest {
            thread_id,
            user_text,
            models,
            user_jwt,
        };
        let delta_room = room.clone();
        let delta_seq = seq.clone();
        let delta_turn_id = turn_id.clone();
        let delta_llm_ttft = first_llm_ms.clone();
        let delta_bistream_tx = bistream_tx.clone();

        self.llm_client
            .stream_chat_turn(llm_req, &clause_tx, &cancel, move |delta| {
                let _ = delta_llm_ttft.compare_exchange(
                    0,
                    turn_start.elapsed().as_millis() as u64,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                );
                let r = delta_room.clone();
                let s = delta_seq.clone();
                let tid = delta_turn_id.clone();
                let bs_tx = delta_bistream_tx.clone();
                async move {
                    if let Some(tx) = bs_tx {
                        let _ = tx.send(delta.clone()).await;
                    }
                    send_signaling(
                        &r,
                        &s,
                        SignalingPayload::AssistantToken {
                            turn_id: tid,
                            text: delta,
                        },
                    )
                    .await;
                }
            })
            .await?;

        drop(bistream_tx);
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
            let llm_ttft_ms = first_llm_ms.load(Ordering::Relaxed) as u32;
            let ttfa_ms = first_audio_ms.load(Ordering::Relaxed) as u32;
            let tts_ttfa_ms = ttfa_ms.saturating_sub(llm_ttft_ms);
            let e2e_ms = turn_start.elapsed().as_millis() as u32;
            eprintln!(
                "[voice-media] turn={} done llm_ttft_ms={} tts_ttfa_ms={} ttfa_ms={} e2e_ms={}",
                turn_id, llm_ttft_ms, tts_ttfa_ms, ttfa_ms, e2e_ms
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

#[allow(clippy::too_many_arguments)]
fn spawn_uplink_audio_pipeline(
    room_name: String,
    mut stream: NativeAudioStream,
    asr_factory: AsrPipelineFactory,
    turn_detector: DualTurnDetectorClient,
    room: Arc<Room>,
    seq: Arc<AtomicU64>,
    playback: Arc<PlaybackBuffer>,
    session_state: Arc<Mutex<MutableSessionState>>,
    active_turn_cancel: Arc<Mutex<Option<(String, CancellationToken)>>>,
    turn_tx: mpsc::Sender<(String, bool)>,
    speech_end_notify: Arc<Notify>,
    cancel: CancellationToken,
) {
    tokio::spawn(async move {
        let requested_mode = session_state.lock().ok().and_then(|st| st.asr_mode);
        let mut pipeline = asr_factory.create_session(requested_mode);
        pipeline.set_silence_ceiling_ms(520);
        eprintln!(
            "[voice-media] room={} uplink ASR pipeline active (mode={}, vad={}, streaming_asr={}, sensevoice={}, neural_turn={})",
            room_name,
            pipeline.mode().as_str(),
            asr_factory.vad_name(),
            asr_factory.streaming_asr_ready(),
            asr_factory.sensevoice_ready(),
            turn_detector.is_neural_configured(),
        );

        let mut barge_in = BargeInController::new(TurnConfig::default());
        let mut last_vad_emit = Instant::now();
        let mut prev_turn_active = false;
        let mut active_asr_turn_seq: u64 = 1;
        let mut turn_check_fired = false;
        let mut last_turn_prob: f32 = 0.0;

        loop {
            let maybe_frame = tokio::select! {
                _ = cancel.cancelled() => break,
                _ = speech_end_notify.notified() => {
                    let client_asr = session_state
                        .lock()
                        .map(|s| s.client_asr_active)
                        .unwrap_or(false);
                    if let Some(utt) = pipeline.flush() {
                        if !client_asr {
                            emit_final_utterance(
                                &room_name,
                                &room,
                                &seq,
                                &turn_tx,
                                &mut active_asr_turn_seq,
                                utt,
                            )
                            .await;
                        }
                    }
                    continue;
                }
                f = stream.next() => f,
            };

            let Some(frame) = maybe_frame else {
                break;
            };

            let pcm: &[i16] = frame.data.as_ref();
            if pcm.is_empty() {
                continue;
            }
            let frame_ms = ((pcm.len() as u64 * 1000) / 16_000).max(10) as u32;

            let client_asr = session_state
                .lock()
                .map(|s| s.client_asr_active)
                .unwrap_or(false);

            // Run decoupled Silero VAD v5 + Zipformer / SenseVoice pipeline.
            let mut pipe_res = pipeline.push_frame(pcm, frame_ms);
            let speaking = pipe_res.is_speech;
            if speaking {
                turn_check_fired = false;
                last_turn_prob = 0.0;
                pipeline.set_silence_ceiling_ms(520);
            } else if pipe_res.final_utterance.is_some() {
                turn_check_fired = false;
                last_turn_prob = 1.0;
                pipeline.set_silence_ceiling_ms(520);
            } else if !client_asr
                && pipeline.in_speech()
                && pipeline.speech_ms() >= 120
                && pipeline.silence_ms() >= 200
                && !turn_check_fired
            {
                turn_check_fired = true;
                let partial_snapshot = pipeline.current_partial().to_string();
                let pcm_snapshot = pipeline.recent_pcm_16k(MAX_TURN_AUDIO_SAMPLES_16K).to_vec();
                let silence_ms = pipeline.silence_ms();
                let pred = turn_detector
                    .predict(&partial_snapshot, &pcm_snapshot, silence_ms)
                    .await;
                last_turn_prob = pred.probability;
                if pred.complete {
                    eprintln!(
                        "[voice-media] room={} dual-turn EARLY COMMIT prob={:.2} (audio={:?} text={:?} mode={} lat={:.1}ms silence={}ms) partial={:?}",
                        room_name, pred.probability, pred.audio_prob, pred.text_prob, pred.mode, pred.latency_ms, silence_ms, partial_snapshot
                    );
                    pipe_res.final_utterance = pipeline.commit_now();
                    turn_check_fired = false;
                    pipeline.set_silence_ceiling_ms(520);
                } else {
                    eprintln!(
                        "[voice-media] room={} dual-turn HOLD prob={:.2} (audio={:?} text={:?} mode={} lat={:.1}ms silence={}ms) -> ceiling=1300ms partial={:?}",
                        room_name, pred.probability, pred.audio_prob, pred.text_prob, pred.mode, pred.latency_ms, silence_ms, partial_snapshot
                    );
                    pipeline.set_silence_ceiling_ms(1300);
                }
            }
            let asr_token_confirmed = pipe_res
                .partial
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty());

            // Server-authoritative utterance state machine:
            // - `speaking` tracks the confirmed utterance lifecycle (`pipeline.is_turn_active()`),
            //   remaining steadily true across mid-sentence breaths and neural-turn HOLD windows
            //   until the turn commits or short noise is discarded (zero client-side magic timers).
            // - Emit immediately on state transitions; otherwise throttle `amplitude` at ~10Hz.
            let turn_active = pipeline.is_turn_active();
            let state_changed = turn_active != prev_turn_active;
            if state_changed || last_vad_emit.elapsed() >= Duration::from_millis(100) {
                prev_turn_active = turn_active;
                last_vad_emit = Instant::now();
                let rms = compute_rms(pcm);
                send_signaling(
                    &room,
                    &seq,
                    SignalingPayload::VadState {
                        speaking: turn_active,
                        amplitude: rms.clamp(0.0, 1.0),
                        turn_complete_prob: if turn_active { 0.0 } else { last_turn_prob },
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
                        let mut g = active_turn_cancel
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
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

            // Streaming Paraformer stays active in background for dual-signal semantic turn
            // detection and barge-in confirmation, but we intentionally do NOT push jittery
            // `TranscriptPartial` drafts to clients; clients render the crisp SenseVoiceSmall
            // `TranscriptFinal` sentence once the utterance completes (Doubao-style UX).
            if let Some(utt) = pipe_res.final_utterance {
                emit_final_utterance(
                    &room_name,
                    &room,
                    &seq,
                    &turn_tx,
                    &mut active_asr_turn_seq,
                    utt,
                )
                .await;
            }
        }
    });
}

async fn emit_final_utterance(
    room_name: &str,
    room: &Arc<Room>,
    seq: &Arc<AtomicU64>,
    turn_tx: &mpsc::Sender<(String, bool)>,
    active_asr_turn_seq: &mut u64,
    utt: FinalUtterance,
) {
    let tid = format!("asr-{}", *active_asr_turn_seq);
    *active_asr_turn_seq += 1;
    eprintln!(
        "[voice-media] room={} ASR final [engine={} lang={} emotion={}]: {:?}",
        room_name, utt.engine, utt.lang, utt.emotion, utt.text
    );
    send_signaling(
        room,
        seq,
        SignalingPayload::TranscriptFinal {
            turn_id: tid,
            text: utt.text.clone(),
        },
    )
    .await;
    let _ = turn_tx.send((utt.text, false)).await;
}

pub(crate) async fn send_signaling(
    room: &Arc<Room>,
    seq: &Arc<AtomicU64>,
    payload: SignalingPayload,
) {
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
