//! LiveKit three-party PSTN call bridge session (`pstn-gateway` participant).
//!
//! Bridges bidirectional audio between `PstnDriver` (8kHz mono PCM) and LiveKit WebRTC
//! (`pstn-uplink` 16kHz mono PCM + mixed 8kHz downlink from `agent-*` and `user-*`),
//! translates hardware call lifecycle events into Proto3 DataChannel `call_state` frames,
//! and executes `send_dtmf`, `human_takeover`, and `hangup_call` commands.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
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
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::audio_dsp::{mix_pcm_saturating, DcBlocker, NlmsEchoCanceller, Upsampler8kTo16k};
use crate::driver::{DriverEvent, PstnDriver};

const MAX_CALL_DURATION: Duration = Duration::from_secs(15 * 60);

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
            publish_json_packet(
                &room,
                serde_json::json!({ "type": "human_takeover", "active": active }).to_string(),
            )
            .await;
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

    pub async fn hangup(&self, reason: &str) -> Result<(), String> {
        let _ = self.driver.hangup().await;
        let ended = {
            let mut g = self.active.lock().unwrap_or_else(|e| e.into_inner());
            g.take()
        };
        if let Some(c) = ended {
            let dur_ms = c
                .answered_at
                .map(|t| t.elapsed().as_millis() as u64)
                .unwrap_or(0);
            if let Some(ref room) = c.room {
                publish_call_state(
                    room,
                    &c.seq,
                    &c.meta,
                    self.driver.driver_kind(),
                    "ended",
                    reason,
                    dur_ms,
                )
                .await;
            }
            c.cancel.cancel();
            self.notify_gateway_call_ended(&c.meta, "ended", reason, dur_ms)
                .await;
        }
        Ok(())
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

        let agent_q: Arc<Mutex<VecDeque<i16>>> = Arc::new(Mutex::new(VecDeque::with_capacity(3200)));
        let user_q: Arc<Mutex<VecDeque<i16>>> = Arc::new(Mutex::new(VecDeque::with_capacity(3200)));
        let latest_far_end: Arc<Mutex<Vec<i16>>> = Arc::new(Mutex::new(vec![0i16; 160]));

        // Task A: Mix 8kHz downlink queues every 20ms and send to phone + feed NLMS reference.
        let dl_agent = agent_q.clone();
        let dl_user = user_q.clone();
        let dl_far = latest_far_end.clone();
        let tx_phone = media.tx_to_phone_8k.clone();
        let dl_cancel = cancel.clone();
        let dl_task = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_millis(20));
            let mut a_buf = [0i16; 160];
            let mut u_buf = [0i16; 160];
            let mut mixed = vec![0i16; 160];
            loop {
                tokio::select! {
                    _ = dl_cancel.cancelled() => break,
                    _ = ticker.tick() => {
                        pop_8k_slice(&dl_agent, &mut a_buf);
                        pop_8k_slice(&dl_user, &mut u_buf);
                        mix_pcm_saturating(&a_buf, &u_buf, &mut mixed);
                        if let Ok(mut far) = dl_far.lock() {
                            far.clear();
                            far.extend_from_slice(&mixed);
                        }
                        let _ = tx_phone.try_send(mixed.clone());
                    }
                }
            }
        });

        // Task B: Process 8kHz uplink from phone -> DC block -> NLMS AEC -> 16kHz LiveKit track.
        let ul_far = latest_far_end.clone();
        let ul_cancel = cancel.clone();
        let ul_task = tokio::spawn(async move {
            let mut dc = DcBlocker::default();
            let mut aec = NlmsEchoCanceller::new(256, 0.20);
            let mut upsampler = Upsampler8kTo16k::new();
            let mut clean_8k = Vec::with_capacity(160);
            let mut pcm_16k = Vec::with_capacity(320);

            loop {
                let maybe_chunk = tokio::select! {
                    _ = ul_cancel.cancelled() => None,
                    c = media.rx_from_phone_8k.recv() => c,
                };
                let Some(mut near_8k) = maybe_chunk else {
                    break;
                };
                dc.process_in_place(&mut near_8k);
                let far_ref = ul_far
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_else(|_| vec![0i16; near_8k.len()]);
                aec.process_frame(&near_8k, &far_ref, &mut clean_8k);
                upsampler.process(&clean_8k, &mut pcm_16k);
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
        });

        let safety_deadline = tokio::time::sleep(MAX_CALL_DURATION);
        tokio::pin!(safety_deadline);

        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = &mut safety_deadline => {
                    eprintln!("[pstn-bridge] call={} reached 15m safety cap, hanging up", req.call_id);
                    let _ = self.hangup("max_duration_exceeded").await;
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
                            self.update_state(&req.call_id, "active", true);
                            publish_call_state(&room, &seq, &req, self.driver.driver_kind(), "active", "", 0).await;
                            let cmd = serde_json::json!({
                                "type": "call_active",
                                "opening_line": req.opening_line,
                            });
                            publish_json_packet(&room, cmd.to_string()).await;
                        }
                        DriverEvent::Ended { reason } => {
                            let _ = self.hangup(&reason).await;
                            break;
                        }
                        DriverEvent::Failed { reason } => {
                            let _ = self.driver.hangup().await;
                            let dur_ms = self.clear_active(&req.call_id);
                            publish_call_state(&room, &seq, &req, self.driver.driver_kind(), "failed", &reason, dur_ms).await;
                            self.notify_gateway_call_ended(&req, "failed", &reason, dur_ms).await;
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
                                    NativeAudioStream::new(remote_audio.rtc_track(), 8_000, 1),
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
                    let _ = self.driver.set_audio_takeover(active).await;
                    let mut g = self.active.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(ref mut c) = *g {
                        c.human_takeover = active;
                        c.state = if active {
                            "human_takeover".to_string()
                        } else {
                            "active".to_string()
                        };
                    }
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

    fn clear_active(&self, call_id: &str) -> u64 {
        let mut g = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if g.as_ref().is_some_and(|c| c.meta.call_id == call_id) {
            g.take()
                .and_then(|c| c.answered_at.map(|t| t.elapsed().as_millis() as u64))
                .unwrap_or(0)
        } else {
            0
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

fn spawn_downlink_track_reader(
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
                if g.len() > 2400 {
                    let drop_n = g.len() - 1200;
                    g.drain(..drop_n);
                }
                g.extend(samples.iter().copied());
            }
        }
    });
}

fn pop_8k_slice(queue: &Arc<Mutex<VecDeque<i16>>>, out: &mut [i16]) {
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

async fn publish_call_state(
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

async fn publish_dtmf_sent(room: &Arc<Room>, seq: &Arc<AtomicU64>, call_id: &str, digit: char) {
    let payload = serde_json::json!({
        "seq": seq.fetch_add(1, Ordering::Relaxed),
        "timestamp_ms": now_epoch_ms(),
        "dtmf_sent": { "call_id": call_id, "digit": digit.to_string() }
    });
    publish_json_packet(room, payload.to_string()).await;
}

async fn publish_json_packet(room: &Arc<Room>, json_str: String) {
    let packet = DataPacket {
        payload: json_str.into_bytes(),
        reliable: true,
        destination_identities: Vec::new(),
        topic: None,
    };
    let _ = room.local_participant().publish_data(packet).await;
}
