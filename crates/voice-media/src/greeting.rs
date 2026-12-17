//! Pre-synthesized first-turn greeting fast-path and outbound-call opening-line cache.
//!
//! Eliminates LLM + TTS cold-path latency on pure turn-1 greetings (e.g. "你好", "hi 你好啊")
//! by playing pre-synthesized 24kHz PCM directly from RAM (<10ms TTFA) while persisting the
//! turn asynchronously to `gateway-server`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use crate::playback::PcmAudioSink;
use crate::tts_client::{resolve_voice_route, TtsClient, TtsVoiceRoute};

const GREETING_REPLIES: &[&str] = &[
    "你好呀！我在呢，有什么可以帮你的？",
    "哈喽！我在听，咱们聊点什么？",
    "嗨，你好！随时可以开始，想聊什么直接说就行。",
];

const PREWARM_VOICES: &[&str] = &["my_voice", "my_voice_calm", "my_voice_bright"];

#[derive(Debug, Clone)]
pub struct CachedGreeting {
    pub text: String,
    pub pcm_24k: Arc<Vec<i16>>,
}

struct VecPcmSink {
    buf: Mutex<Vec<i16>>,
}

impl VecPcmSink {
    fn new() -> Self {
        Self {
            buf: Mutex::new(Vec::with_capacity(24_000 * 3)),
        }
    }

    fn into_vec(self) -> Vec<i16> {
        self.buf.into_inner().unwrap_or_else(|e| e.into_inner())
    }
}

impl PcmAudioSink for VecPcmSink {
    fn push_pcm24k(&self, samples: &[i16]) {
        if let Ok(mut guard) = self.buf.lock() {
            guard.extend_from_slice(samples);
        }
    }
}

/// Returns `true` when `raw` is a pure short greeting with no substantive question attached.
pub fn is_pure_greeting(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 16 {
        return false;
    }
    let normalized: String = trimmed
        .chars()
        .filter(|ch| {
            !ch.is_whitespace()
                && !matches!(
                    ch,
                    '，' | '。' | '！' | '？' | '、' | ',' | '.' | '!' | '?' | '~' | '～' | '-'
                )
        })
        .flat_map(|ch| ch.to_lowercase())
        .collect();
    if normalized.is_empty() {
        return false;
    }
    // Strip trailing Chinese modal particles ("你好啊" -> "你好", "hi你好呀" -> "hi你好").
    let core = normalized.trim_end_matches(|ch| matches!(ch, '啊' | '呀' | '哇' | '哦' | '呢' | '哈' | '呐'));
    matches!(
        core,
        "你好"
            | "您好"
            | "hi"
            | "hello"
            | "hey"
            | "哈喽"
            | "哈啰"
            | "嗨"
            | "在吗"
            | "在不在"
            | "喂"
            | "喂你好"
            | "哎你好"
            | "诶你好"
            | "啊你好"
            | "嗯你好"
            | "hi你好"
            | "hello你好"
            | "hey你好"
            | "嗨你好"
            | "哈喽你好"
            | "哈喽在吗"
            | "早上好"
            | "上午好"
            | "中午好"
            | "下午好"
            | "晚上好"
            | "早安"
            | "晚安"
    )
}

/// In-memory cache of pre-synthesized 24kHz PCM greeting replies keyed by CosyVoice2 speaker name.
#[derive(Clone)]
pub struct GreetingCache {
    entries: Arc<Mutex<HashMap<String, Vec<CachedGreeting>>>>,
    cursor: Arc<AtomicUsize>,
}

impl Default for GreetingCache {
    fn default() -> Self {
        Self::new()
    }
}

impl GreetingCache {
    pub fn new() -> Self {
        Self {
            entries: Arc::new(Mutex::new(HashMap::new())),
            cursor: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Picks the next cached greeting reply for `voice_id` if available (only for speed ~ 1.0).
    pub fn pick(&self, voice_id: &str, speed: f32) -> Option<CachedGreeting> {
        if (speed - 1.0).abs() > 0.08 {
            return None;
        }
        let speaker = match resolve_voice_route(voice_id) {
            TtsVoiceRoute::CosyVoice2 { speaker } => speaker,
            TtsVoiceRoute::EdgeTts { .. } => return None,
        };
        let guard = self.entries.lock().ok()?;
        let list = guard.get(&speaker)?;
        if list.is_empty() {
            return None;
        }
        let idx = self.cursor.fetch_add(1, Ordering::Relaxed) % list.len();
        Some(list[idx].clone())
    }

    /// Spawns a non-blocking background pre-synthesis task on startup.
    pub fn spawn_prewarm(&self, tts_client: TtsClient) {
        let cache = self.clone();
        tokio::spawn(async move {
            // Wait briefly for cosyvoice-tts to finish warmup on cold boot.
            const MAX_ATTEMPTS: u32 = 6;
            for attempt in 1..=MAX_ATTEMPTS {
                let mut total_cached = 0usize;
                let mut tts_unreachable = false;
                for &speaker in PREWARM_VOICES {
                    let already = cache
                        .entries
                        .lock()
                        .ok()
                        .and_then(|m| m.get(speaker).map(|v| v.len()))
                        .unwrap_or(0);
                    if already >= GREETING_REPLIES.len() {
                        total_cached += already;
                        continue;
                    }
                    let mut list = Vec::with_capacity(GREETING_REPLIES.len());
                    for &reply in GREETING_REPLIES {
                        let sink = VecPcmSink::new();
                        let cancel = CancellationToken::new();
                        let ttfa = Arc::new(AtomicU64::new(0));
                        let voice_id = format!("local:cosyvoice2:{}", speaker);
                        match tts_client
                            .stream_clause(&voice_id, 1.0, reply, &sink, &cancel, Instant::now(), &ttfa)
                            .await
                        {
                            Ok(()) => {
                                let pcm = sink.into_vec();
                                if pcm.len() >= 2_400 {
                                    list.push(CachedGreeting {
                                        text: reply.to_string(),
                                        pcm_24k: Arc::new(pcm),
                                    });
                                }
                            }
                            Err(err) => {
                                if attempt == 1 || attempt == MAX_ATTEMPTS {
                                    eprintln!(
                                        "[voice-media] greeting prewarm attempt={}/{} spk={} skipped: {}",
                                        attempt, MAX_ATTEMPTS, speaker, err
                                    );
                                }
                                tts_unreachable = true;
                                break;
                            }
                        }
                    }
                    if !list.is_empty() {
                        total_cached += list.len();
                        if let Ok(mut guard) = cache.entries.lock() {
                            guard.insert(speaker.to_string(), list);
                        }
                    }
                    if tts_unreachable {
                        break;
                    }
                }
                if total_cached >= PREWARM_VOICES.len() * GREETING_REPLIES.len() {
                    eprintln!(
                        "[voice-media] greeting fast-path cache ready ({} replies across {} voices)",
                        total_cached,
                        PREWARM_VOICES.len()
                    );
                    return;
                }
                if attempt < MAX_ATTEMPTS {
                    tokio::time::sleep(Duration::from_secs(10)).await;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_pure_greetings_and_rejects_real_questions() {
        assert!(is_pure_greeting("你好"));
        assert!(is_pure_greeting("hi 你好啊"));
        assert!(is_pure_greeting("Hello!"));
        assert!(is_pure_greeting("哈喽，在吗？"));
        assert!(!is_pure_greeting("你好，帮我查一下今天的天气"));
        assert!(!is_pure_greeting("我焰帮我聊什么你觉得有什么好聊的呢"));
        assert!(!is_pure_greeting(""));
    }
}
