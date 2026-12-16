//! VoiceEngine configuration, HTTP/TTS/ASR client ownership, and RAII session registry.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::asr_pipeline::AsrPipelineFactory;
use crate::greeting::GreetingCache;
use crate::llm_client::GatewayLlmClient;
use crate::rtc::room_session::run_room_session;
use crate::tts_client::TtsClient;
use crate::turn_detector::DualTurnDetectorClient;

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
    #[serde(default)]
    pub call_mode: Option<String>,
    #[serde(default)]
    pub target_audio_identity: Option<String>,
    #[serde(default)]
    pub system_prompt_override: Option<String>,
    #[serde(default)]
    pub opening_line: Option<String>,
    #[serde(default)]
    pub call_id: Option<String>,
    #[serde(default)]
    pub phone_number: Option<String>,
    #[serde(default)]
    pub contact_name: Option<String>,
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

type SessionMap = HashMap<String, (u64, CancellationToken)>;

/// RAII guard guaranteeing that a room entry is removed from `VoiceEngine::sessions`
/// on every exit path (early `Room::connect`/`publish_track` error, clean close, or panic),
/// without ever removing a newer replacement session for the same `room_name`.
struct SessionRegistryGuard {
    sessions: Arc<Mutex<SessionMap>>,
    room_name: String,
    generation: u64,
}

impl Drop for SessionRegistryGuard {
    fn drop(&mut self) {
        let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((gen_id, _)) = guard.get(&self.room_name) {
            if *gen_id == self.generation {
                guard.remove(&self.room_name);
            }
        }
    }
}

/// Registry of active LiveKit voice rooms.
#[derive(Clone)]
pub struct VoiceEngine {
    pub(crate) cfg: VoiceEngineConfig,
    pub(crate) llm_client: GatewayLlmClient,
    pub(crate) tts_client: TtsClient,
    pub(crate) turn_detector: DualTurnDetectorClient,
    pub(crate) greeting_cache: GreetingCache,
    sessions: Arc<Mutex<SessionMap>>,
    next_generation: Arc<AtomicU64>,
    last_tts_warmup: Arc<Mutex<Option<Instant>>>,
    active_warmup_cancel: Arc<Mutex<Option<CancellationToken>>>,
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
            next_generation: Arc::new(AtomicU64::new(1)),
            last_tts_warmup: Arc::new(Mutex::new(None)),
            active_warmup_cancel: Arc::new(Mutex::new(None)),
        }
    }

    /// Immediately cancels any in-flight background TTS warmup so a live user turn
    /// never contends for the local GPU lock.
    pub(crate) fn cancel_in_flight_warmup(&self) {
        if let Ok(mut guard) = self.active_warmup_cancel.lock() {
            if let Some(tok) = guard.take() {
                tok.cancel();
            }
        }
    }

    /// Concurrently warms up the persistent upstream LLM HTTP/2 connection + prompt cache
    /// and wakes the local TTS GPU (debounced by 15s, `max_chunks=1`, `skip_if_busy=true`).
    pub(crate) fn spawn_session_warmup(
        &self,
        reason: &'static str,
        thread_id: String,
        user_jwt: String,
        voice_id: String,
        models: serde_json::Map<String, serde_json::Value>,
        system_prompt_override: Option<String>,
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
        let warmup_cancel = CancellationToken::new();
        if should_warm_tts {
            if let Ok(mut guard) = self.active_warmup_cancel.lock() {
                if let Some(prev) = guard.replace(warmup_cancel.clone()) {
                    prev.cancel();
                }
            }
        }
        let llm_client = self.llm_client.clone();
        let tts_client = self.tts_client.clone();
        tokio::spawn(async move {
            let llm_fut = llm_client.warmup_voice_llm(
                &thread_id,
                &user_jwt,
                &models,
                system_prompt_override.as_deref(),
            );
            let tts_fut = async {
                if should_warm_tts {
                    Some(tts_client.warmup_cosyvoice(&voice_id, &warmup_cancel).await)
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
        let generation = self.next_generation.fetch_add(1, Ordering::Relaxed);

        {
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((_, prev)) = guard.insert(room_name.clone(), (generation, cancel.clone())) {
                prev.cancel();
            }
        }

        let engine = self.clone();
        tokio::spawn(async move {
            let room_key = req.room_name.clone();
            let _registry_guard = SessionRegistryGuard {
                sessions: engine.sessions.clone(),
                room_name: room_key.clone(),
                generation,
            };
            if let Err(err) = run_room_session(&engine, req, cancel).await {
                eprintln!("[voice-media] room={} session error: {}", room_key, err);
            } else {
                eprintln!("[voice-media] room={} session closed cleanly", room_key);
            }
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
        if let Some((_, tok)) = guard.remove(room_name) {
            tok.cancel();
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_guard_removes_matching_generation_and_preserves_replacement() {
        let sessions: Arc<Mutex<SessionMap>> = Arc::new(Mutex::new(HashMap::new()));
        let tok1 = CancellationToken::new();
        sessions
            .lock()
            .unwrap()
            .insert("room-a".to_string(), (1, tok1));

        {
            let _guard1 = SessionRegistryGuard {
                sessions: sessions.clone(),
                room_name: "room-a".to_string(),
                generation: 1,
            };
            // Replace with generation 2 before guard1 drops
            sessions
                .lock()
                .unwrap()
                .insert("room-a".to_string(), (2, CancellationToken::new()));
        }
        // Generation 2 must still be present
        assert_eq!(sessions.lock().unwrap().get("room-a").map(|v| v.0), Some(2));

        {
            let _guard2 = SessionRegistryGuard {
                sessions: sessions.clone(),
                room_name: "room-a".to_string(),
                generation: 2,
            };
        }
        // Generation 2 removed on drop even though its token was never cancelled
        assert!(sessions.lock().unwrap().is_empty());
    }
}
