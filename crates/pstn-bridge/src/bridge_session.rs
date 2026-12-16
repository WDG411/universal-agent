//! LiveKit three-party PSTN call bridge session (`pstn-gateway` participant).
//!
//! Bridges bidirectional audio between `PstnDriver` (8kHz mono PCM) and LiveKit WebRTC
//! (`pstn-uplink` 16kHz mono PCM + mixed 8kHz downlink from `agent-*` and `user-*`),
//! translates hardware call lifecycle events into Proto3 DataChannel `call_state` frames,
//! and executes `send_dtmf`, `human_takeover`, and `hangup_call` commands.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use livekit::options::TrackPublishOptions;
use livekit::prelude::*;
use livekit::webrtc::audio_frame::AudioFrame;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use livekit::webrtc::prelude::{AudioSourceOptions, RtcAudioSource};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::audio_dsp::{
    configured_aec_delay_ms, mix_pcm_saturating, AudioDiagnosticsTracker, WebRtcPstnAudioProcessor,
};
use crate::bridge_io::{
    pop_pcm_slice, publish_call_state, publish_dtmf_sent, publish_json_packet,
    spawn_downlink_track_reader,
};
use crate::driver::{DriverEvent, PstnDriver};

const MAX_CALL_DURATION: Duration = Duration::from_secs(15 * 60);
const MAX_UNANSWERED_DURATION: Duration = Duration::from_secs(55);
const HANGUP_SIGNAL_FLUSH_DELAY: Duration = Duration::from_millis(80);

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StartBridgeCallRequest {
    pub call_id: String,
    pub thread_id: String,
    pub room_name: String,
    pub livekit_url: String,
    pub pstn_token: String,
    pub phone_number: String,
    #[serde(default)]
    pub contact_name: String,
    #[serde(default)]
    pub opening_line: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActiveBridgeCallSnapshot {
    pub call_id: String,
    pub thread_id: String,
    pub room_name: String,
    pub phone_number: String,
    pub contact_name: String,
    pub state: String,
    pub human_takeover: bool,
    pub duration_ms: u64,
}

#[derive(Clone)]
pub struct BridgeCallManager {
    driver: Arc<dyn PstnDriver>,
    http: reqwest::Client,
    gateway_base_url: String,
    internal_secret: String,
    active: Arc<Mutex<Option<RunningBridgeCall>>>,
}

struct RunningBridgeCall {
    meta: StartBridgeCallRequest,
    state: String,
    human_takeover: bool,
    answered_at: Option<Instant>,
    cancel: CancellationToken,
    room: Option<Arc<Room>>,
    seq: Arc<AtomicU64>,
}

impl BridgeCallManager {
    pub fn new(
        driver: Arc<dyn PstnDriver>,
        gateway_base_url: String,
        internal_secret: String,
    ) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .build()
            .expect("reqwest client");
        Self {
            driver,
            http,
            gateway_base_url,
            internal_secret,
            active: Arc::new(Mutex::new(None)),
        }
    }

    pub fn driver(&self) -> &Arc<dyn PstnDriver> {
        &self.driver
    }

    pub fn active_snapshot(&self) -> Option<ActiveBridgeCallSnapshot> {
        let g = self.active.lock().unwrap_or_else(|e| e.into_inner());
        let c = g.as_ref()?;
        let duration_ms = c
            .answered_at
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(0);
        Some(ActiveBridgeCallSnapshot {
            call_id: c.meta.call_id.clone(),
            thread_id: c.meta.thread_id.clone(),
            room_name: c.meta.room_name.clone(),
            phone_number: c.meta.phone_number.clone(),
            contact_name: c.meta.contact_name.clone(),
            state: c.state.clone(),
            human_takeover: c.human_takeover,
            duration_ms,
        })
    }

    pub async fn start_call(
        &self,
        req: StartBridgeCallRequest,
    ) -> Result<ActiveBridgeCallSnapshot, String> {
        {
            let g = self.active.lock().unwrap_or_else(|e| e.into_inner());
            if g.is_some() {
                return Err("当前已有进行中的电话任务，请先挂断后再拨打".to_string());
            }
        }

        let (event_tx, event_rx) = mpsc::channel::<DriverEvent>(32);
        let media = self.driver.dial(&req.phone_number, event_tx).await?;
        let cancel = CancellationToken::new();
        let seq = Arc::new(AtomicU64::new(10_000));

        {
            let mut g = self.active.lock().unwrap_or_else(|e| e.into_inner());
            *g = Some(RunningBridgeCall {
                meta: req.clone(),
                state: "dialing".to_string(),
                human_takeover: false,
                answered_at: None,
                cancel: cancel.clone(),
                room: None,
                seq: seq.clone(),
            });
        }

        let snap = self.active_snapshot().unwrap();
        let mgr = self.clone();
        tokio::spawn(async move {
            mgr.run_session_loop(req, media, event_rx, seq, cancel).await;
        });

        Ok(snap)
    }

    pub async fn set_takeover(&self, active: bool) -> Result<(), String> {
        self.apply_takeover_internal(active, true).await
    }

    async fn apply_takeover_internal(
        &self,
        active: bool,
        broadcast_control_cmd: bool,
    ) -> Result<(), String> {
        self.driver.set_audio_takeover(active).await?;
        let (room_opt, seq, meta, dur_ms) = {
            let mut g = self.active.lock().unwrap_or_else(|e| e.into_inner());
            let Some(ref mut c) = *g else {
                return Err("当前无活跃通话".to_string());
            };
            c.human_takeover = active;
            c.state = if active {
                "human_takeover".to_string()
            } else {
                "active".to_string()
            };
            let d = c
                .answered_at
                .map(|t| t.elapsed().as_millis() as u64)
                .unwrap_or(0);
            (c.room.clone(), c.seq.clone(), c.meta.clone(), d)
        };
        if let Some(room) = room_opt {
            if broadcast_control_cmd {
                publish_json_packet(
                    &room,
                    serde_json::json!({ "type": "human_takeover", "active": active }).to_string(),
                )
                .await;
            }
            publish_call_state(
                &room,
                &seq,
                &meta,
                self.driver.driver_kind(),
                if active { "human_takeover" } else { "active" },
                if active { "user_takeover" } else { "ai_resumed" },
                dur_ms,
            )
            .await;
        }
        Ok(())
    }

    pub async fn send_dtmf_digits(&self, digits: &str) -> Result<(), String> {
        let valid: Vec<char> = digits
            .chars()
            .filter(|c| c.is_ascii_digit() || *c == '*' || *c == '#')
            .collect();
        if valid.is_empty() {
            return Err("未包含有效 DTMF 按键（0-9、*、#）".to_string());
        }
        let (room_opt, seq, call_id) = {
            let g = self.active.lock().unwrap_or_else(|e| e.into_inner());
            let Some(ref c) = *g else {
                return Err("当前无活跃通话".to_string());
            };
            (c.room.clone(), c.seq.clone(), c.meta.call_id.clone())
        };
        for (i, ch) in valid.iter().enumerate() {
            if i > 0 {
                tokio::time::sleep(Duration::from_millis(180)).await;
            }
            self.driver.send_dtmf(*ch).await?;
            if let Some(ref room) = room_opt {
                publish_dtmf_sent(room, &seq, &call_id, *ch).await;
            }
        }
        Ok(())
    }

    pub async fn send_whisper(&self, text: &str, speak_now: bool) -> Result<(), String> {
        let cleaned = text.trim();
        if cleaned.is_empty() {
            return Err("提词内容不能为空".to_string());
        }
        let (room_opt, call_id) = {
            let g = self.active.lock().unwrap_or_else(|e| e.into_inner());
            let Some(ref c) = *g else {
                return Err("当前无活跃通话".to_string());
            };
            (c.room.clone(), c.meta.call_id.clone())
        };
        if let Some(ref room) = room_opt {
            let cmd = serde_json::json!({
                "type": "whisper_hint",
                "text": cleaned,
                "speak_now": speak_now,
            });
            publish_json_packet(room, cmd.to_string()).await;
            eprintln!(
                "[pstn-bridge] call={} broadcast whisper_hint (speak_now={}): {:?}",
                call_id, speak_now, cleaned
            );
            Ok(())
        } else {
            Err("实时语音房间尚未连接，请稍后重试".to_string())
        }
    }

    pub async fn hangup(&self, reason: &str) -> Result<(), String> {
        self.finalize_call(None, None, reason).await;
        Ok(())
    }

    /// Single idempotent terminal exit for every call outcome (user hangup, remote hangup,
    /// carrier failure prompt, unanswered timeout, driver failure, or room disconnect).
    async fn finalize_call(
        &self,
        expected_call_id: Option<&str>,
        forced_state: Option<&str>,
        reason: &str,
    ) {
        let _ = self.driver.hangup().await;
        let ended = {
            let mut g = self.active.lock().unwrap_or_else(|e| e.into_inner());
            let matches_target = match (g.as_ref(), expected_call_id) {
                (Some(c), Some(id)) => c.meta.call_id == id,
                (Some(_), None) => true,
                (None, _) => false,
            };
            if matches_target {
                g.take()
            } else {
                None
            }
        };
        if let Some(c) = ended {
            let answered = c.answered_at.is_some();
            let dur_ms = c
                .answered_at
                .map(|t| t.elapsed().as_millis() as u64)
                .unwrap_or(0);
            let final_state = forced_state.unwrap_or_else(|| resolve_final_state(answered, reason));
            if let Some(ref room) = c.room {
                publish_json_packet(
                    room,
                    serde_json::json!({ "type": "hangup_call", "reason": reason }).to_string(),
                )
                .await;
                publish_call_state(
                    room,
                    &c.seq,
                    &c.meta,
                    self.driver.driver_kind(),
                    final_state,
                    reason,
                    dur_ms,
                )
                .await;
                tokio::time::sleep(HANGUP_SIGNAL_FLUSH_DELAY).await;
            }
            c.cancel.cancel();
            self.notify_gateway_call_ended(&c.meta, final_state, reason, dur_ms)
                .await;
        }
    }

    async fn run_session_loop(
        &self,
        req: StartBridgeCallRequest,
        mut media: crate::driver::CallMediaChannels,
        mut driver_events: mpsc::Receiver<DriverEvent>,
        seq: Arc<AtomicU64>,
        cancel: CancellationToken,
    ) {
        let (room, mut room_events) =
            match Room::connect(&req.livekit_url, &req.pstn_token, RoomOptions::default()).await {
                Ok(pair) => pair,
                Err(err) => {
                    eprintln!("[pstn-bridge] Room::connect failed: {}", err);
                    let _ = self.hangup("livekit_connect_failed").await;
                    return;
                }
            };
        let room = Arc::new(room);
        {
            let mut g = self.active.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ref mut c) = *g {
                if c.meta.call_id == req.call_id {
                    c.room = Some(room.clone());
                }
            }
        }

        let uplink_source = NativeAudioSource::new(AudioSourceOptions::default(), 16_000, 1, 60);
        let uplink_track = LocalAudioTrack::create_audio_track(
            "pstn-uplink",
            RtcAudioSource::Native(uplink_source.clone()),
        );
        let mut pub_opts = TrackPublishOptions::default();
        pub_opts.source = TrackSource::Microphone;
        if let Err(err) = room
            .local_participant()
            .publish_track(LocalTrack::Audio(uplink_track), pub_opts)
            .await
        {
            eprintln!("[pstn-bridge] publish_track failed: {}", err);
            let _ = self.hangup("publish_track_failed").await;
            return;
        }

        publish_call_state(
            &room,
            &seq,
            &req,
            self.driver.driver_kind(),
            "dialing",
            "",
            0,
        )
        .await;

        let agent_q: Arc<Mutex<VecDeque<i16>>> = Arc::new(Mutex::new(VecDeque::with_capacity(6400)));
        let user_q: Arc<Mutex<VecDeque<i16>>> = Arc::new(Mutex::new(VecDeque::with_capacity(6400)));
        let call_answered = Arc::new(AtomicBool::new(false));
        let delay_ms = configured_aec_delay_ms();
        let apm_shared = Arc::new(Mutex::new(WebRtcPstnAudioProcessor::new(delay_ms)));
        let diag_shared = Arc::new(Mutex::new(AudioDiagnosticsTracker::new(
            req.call_id.clone(),
            delay_ms,
        )));
        eprintln!(
            "[pstn-bridge][aec] call={} initialized native 16kHz WebRTC APM (delay_ms={})",
            req.call_id, delay_ms
        );

        // Task A: Mix 16kHz downlink queues every 20ms, feed WebRTC AEC3 reverse stream natively
        // at 16kHz, and send to phone driver.
        let dl_agent = agent_q.clone();
        let dl_user = user_q.clone();
        let dl_apm = apm_shared.clone();
        let dl_diag = diag_shared.clone();
        let dl_answered = call_answered.clone();
        let tx_phone = media.tx_to_phone_16k.clone();
        let dl_cancel = cancel.clone();
        let dl_task = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_millis(20));
            let mut a_buf = [0i16; 320];
            let mut u_buf = [0i16; 320];
            let mut mixed = vec![0i16; 320];
            loop {
                tokio::select! {
                    _ = dl_cancel.cancelled() => break,
                    _ = ticker.tick() => {
                        pop_pcm_slice(&dl_agent, &mut a_buf);
                        pop_pcm_slice(&dl_user, &mut u_buf);
                        if dl_answered.load(Ordering::Relaxed) {
                            mix_pcm_saturating(&a_buf, &u_buf, &mut mixed);
                            if let Ok(mut apm) = dl_apm.lock() {
                                let (far_sq, far_n) = apm.feed_far_16k(&mixed);
                                if let Ok(mut diag) = dl_diag.lock() {
                                    diag.record_far(far_sq, far_n);
                                }
                            }
                        } else {
                            mixed.fill(0);
                        }
                        let _ = tx_phone.try_send(mixed.clone());
                    }
                }
            }
        });

        // Task B: Process 16kHz uplink from phone directly through WebRTC APM (AEC3+NS+HPF+AGC).
        // While unanswered, emit clean 16kHz silence so ringback tones never enter VAD/ASR.
        let ul_apm = apm_shared.clone();
        let ul_diag = diag_shared.clone();
        let ul_answered = call_answered.clone();
        let ul_cancel = cancel.clone();
        let ul_task = tokio::spawn(async move {
            let mut pcm_16k = Vec::with_capacity(320);

            loop {
                let maybe_chunk = tokio::select! {
                    _ = ul_cancel.cancelled() => None,
                    c = media.rx_from_phone_16k.recv() => c,
                };
                let Some(near_16k) = maybe_chunk else {
                    break;
                };
                if ul_answered.load(Ordering::Relaxed) {
                    if let Ok(mut apm) = ul_apm.lock() {
                        let (near_sq, out_sq, samples) = apm.process_near_16k(&near_16k, &mut pcm_16k);
                        let errs = apm.apm_errors();
                        if let Ok(mut diag) = ul_diag.lock() {
                            diag.record_near_out(near_sq, out_sq, samples, errs);
                        }
                    }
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
            let errs = ul_apm.lock().map(|a| a.apm_errors()).unwrap_or(0);
            if let Ok(mut diag) = ul_diag.lock() {
                diag.flush_final(errs);
            }
        });

        let safety_deadline = tokio::time::sleep(MAX_CALL_DURATION);
        tokio::pin!(safety_deadline);
        let unanswered_deadline = tokio::time::sleep(MAX_UNANSWERED_DURATION);
        tokio::pin!(unanswered_deadline);
        let mut is_answered = false;

        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = &mut safety_deadline => {
                    eprintln!("[pstn-bridge] call={} reached 15m safety cap, hanging up", req.call_id);
                    let _ = self.hangup("max_duration_exceeded").await;
                    break;
                }
                _ = &mut unanswered_deadline, if !is_answered => {
                    eprintln!(
                        "[pstn-bridge] call={} unanswered after {}s, hanging up",
                        req.call_id,
                        MAX_UNANSWERED_DURATION.as_secs()
                    );
                    let _ = self.hangup("no_answer_timeout").await;
                    break;
                }
                maybe_dev_ev = driver_events.recv() => {
                    let Some(dev_ev) = maybe_dev_ev else { break; };
                    match dev_ev {
                        DriverEvent::Dialing => {
                            self.update_state(&req.call_id, "dialing", false);
                            publish_call_state(&room, &seq, &req, self.driver.driver_kind(), "dialing", "", 0).await;
                        }
                        DriverEvent::Ringing => {
                            self.update_state(&req.call_id, "ringing", false);
                            publish_call_state(&room, &seq, &req, self.driver.driver_kind(), "ringing", "", 0).await;
                        }
                        DriverEvent::Active => {
                            is_answered = true;
                            call_answered.store(true, Ordering::Relaxed);
                            self.update_state(&req.call_id, "active", true);
                            publish_call_state(&room, &seq, &req, self.driver.driver_kind(), "active", "", 0).await;
                            let cmd = serde_json::json!({
                                "type": "call_active",
                                "opening_line": req.opening_line,
                            });
                            publish_json_packet(&room, cmd.to_string()).await;
                        }
                        DriverEvent::Ended { reason } => {
                            self.finalize_call(Some(&req.call_id), None, &reason).await;
                            break;
                        }
                        DriverEvent::Failed { reason } => {
                            self.finalize_call(Some(&req.call_id), Some("failed"), &reason)
                                .await;
                            break;
                        }
                    }
                }
                maybe_lk = room_events.recv() => {
                    let Some(lk_ev) = maybe_lk else { break; };
                    match lk_ev {
                        RoomEvent::TrackSubscribed {
                            track: RemoteTrack::Audio(remote_audio),
                            participant,
                            ..
                        } => {
                            let id = participant.identity().as_str().to_string();
                            let target_q = if id.starts_with("agent") {
                                Some(agent_q.clone())
                            } else if id.starts_with("user") {
                                Some(user_q.clone())
                            } else {
                                None
                            };
                            if let Some(q) = target_q {
                                spawn_downlink_track_reader(
                                    NativeAudioStream::new(remote_audio.rtc_track(), 16_000, 1),
                                    q,
                                    cancel.clone(),
                                );
                            }
                        }
                        RoomEvent::DataReceived { payload, .. } => {
                            if let Ok(raw) = std::str::from_utf8(&payload) {
                                self.handle_room_control_json(raw).await;
                            }
                        }
                        RoomEvent::Disconnected { .. } => {
                            let _ = self.hangup("livekit_disconnected").await;
                            break;
                        }
                        _ => {}
                    }
                }
            }
        }

        cancel.cancel();
        dl_task.abort();
        ul_task.abort();
        let _ = room.close().await;
    }

    async fn handle_room_control_json(&self, raw: &str) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) else {
            return;
        };
        let Some(cmd_type) = v.get("type").and_then(|t| t.as_str()) else {
            return;
        };
        match cmd_type {
            "send_dtmf" => {
                if let Some(digits) = v.get("digits").and_then(|d| d.as_str()) {
                    let _ = self.send_dtmf_digits(digits).await;
                }
            }
            "human_takeover" => {
                if let Some(active) = v.get("active").and_then(|a| a.as_bool()) {
                    let _ = self.apply_takeover_internal(active, false).await;
                }
            }
            "hangup_call" => {
                let reason = v
                    .get("reason")
                    .and_then(|r| r.as_str())
                    .unwrap_or("hangup_requested");
                let _ = self.hangup(reason).await;
            }
            _ => {}
        }
    }

    fn update_state(&self, call_id: &str, state: &str, mark_answered: bool) {
        let mut g = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ref mut c) = *g {
            if c.meta.call_id == call_id {
                c.state = state.to_string();
                if mark_answered && c.answered_at.is_none() {
                    c.answered_at = Some(Instant::now());
                }
            }
        }
    }

    async fn notify_gateway_call_ended(
        &self,
        meta: &StartBridgeCallRequest,
        final_state: &str,
        reason: &str,
        duration_ms: u64,
    ) {
        if self.gateway_base_url.trim().is_empty() || self.internal_secret.trim().is_empty() {
            return;
        }
        let url = format!(
            "{}/api/pstn/internal/call-ended",
            self.gateway_base_url.trim_end_matches('/')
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
        });
        let _ = self
            .http
            .post(&url)
            .header("x-internal-secret", &self.internal_secret)
            .json(&body)
            .send()
            .await;
    }
}

pub(crate) fn resolve_final_state(answered: bool, reason: &str) -> &'static str {
    if reason == "carrier_no_answer" || (!answered && reason != "user_hangup") {
        "failed"
    } else {
        "ended"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_final_call_state_consistently_across_unanswered_and_answered_paths() {
        assert_eq!(resolve_final_state(false, "no_answer_timeout"), "failed");
        assert_eq!(resolve_final_state(false, "no_answer_or_rejected"), "failed");
        assert_eq!(resolve_final_state(false, "user_hangup"), "ended");
        assert_eq!(resolve_final_state(true, "carrier_no_answer"), "failed");
        assert_eq!(resolve_final_state(true, "ai_completed"), "ended");
        assert_eq!(resolve_final_state(true, "remote_or_local_hangup"), "ended");
    }
}
