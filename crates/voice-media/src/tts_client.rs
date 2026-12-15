//! Streaming TTS client supporting CosyVoice2 (native 24kHz PCM) and Edge-TTS (MP3 -> ffmpeg).
//!
//! Uses a reusable `PcmByteDecoder` scratch buffer to decode odd/arbitrary HTTP chunk
//! boundaries into 24kHz `i16` PCM with zero per-chunk heap allocations.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_util::sync::CancellationToken;

use crate::playback::PcmAudioSink;

/// Maximum wait time for a single CosyVoice2 WebSocket frame before failing the turn.
const WS_READ_TIMEOUT: Duration = Duration::from_secs(25);

/// Resolved TTS backend route for a normalized voice identifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TtsVoiceRoute {
    CosyVoice2 { speaker: String },
    EdgeTts { voice: String },
}

impl TtsVoiceRoute {
    pub fn format(&self) -> &'static str {
        match self {
            Self::CosyVoice2 { .. } => "pcm",
            Self::EdgeTts { .. } => "mp3",
        }
    }

    pub fn speaker_name(&self) -> &str {
        match self {
            Self::CosyVoice2 { speaker } => speaker,
            Self::EdgeTts { voice } => voice,
        }
    }
}

/// Normalizes an optional voice ID, defaulting to `local:cosyvoice2:my_voice`.
pub fn normalize_voice_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "local:cosyvoice2:my_voice".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Maps a voice identifier to either `CosyVoice2` or `EdgeTts`.
pub fn resolve_voice_route(voice_id: &str) -> TtsVoiceRoute {
    let is_edge = voice_id.starts_with("zh-") || voice_id.starts_with("local:edge-tts:");
    let spk = voice_id
        .strip_prefix("local:cosyvoice2:")
        .or_else(|| voice_id.strip_prefix("local:edge-tts:"))
        .unwrap_or(voice_id)
        .trim();
    let spk = if spk.is_empty() { "my_voice" } else { spk };

    if is_edge {
        TtsVoiceRoute::EdgeTts {
            voice: spk.to_string(),
        }
    } else {
        TtsVoiceRoute::CosyVoice2 {
            speaker: spk.to_string(),
        }
    }
}

/// Strips Markdown formatting symbols that should not be spoken aloud by TTS (clause-level, trimmed).
pub fn clean_text_for_tts(raw: &str) -> String {
    clean_token_for_tts(raw).trim().to_string()
}

/// Strips Markdown formatting symbols from a streaming LLM token WITHOUT trimming whitespace,
/// preserving inter-word spaces in English/bilingual bistream TTS.
pub fn clean_token_for_tts(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(ch, '*' | '`' | '#' | '~' | '>' | '|') {
            continue;
        }
        out.push(ch);
    }
    out
}

/// Stateful s16le byte-stream decoder that reuses a single `Vec<i16>` scratch buffer.
#[derive(Debug)]
pub struct PcmByteDecoder {
    carry: Option<u8>,
    scratch: Vec<i16>,
}

impl Default for PcmByteDecoder {
    fn default() -> Self {
        Self::with_capacity(4096)
    }
}

impl PcmByteDecoder {
    pub fn with_capacity(sample_capacity: usize) -> Self {
        Self {
            carry: None,
            scratch: Vec::with_capacity(sample_capacity),
        }
    }

    /// Decodes `chunk` (combining any trailing odd byte from the previous chunk)
    /// into the internal reusable buffer and returns a slice of decoded `i16` samples.
    pub fn decode_chunk(&mut self, chunk: &[u8]) -> &[i16] {
        self.scratch.clear();
        if chunk.is_empty() {
            return &self.scratch;
        }
        let needed = (chunk.len() + usize::from(self.carry.is_some())) / 2;
        if self.scratch.capacity() < needed {
            self.scratch.reserve(needed - self.scratch.capacity());
        }

        let mut idx = 0usize;
        if let Some(prev) = self.carry.take() {
            self.scratch.push(i16::from_le_bytes([prev, chunk[0]]));
            idx = 1;
        }
        while idx + 1 < chunk.len() {
            self.scratch
                .push(i16::from_le_bytes([chunk[idx], chunk[idx + 1]]));
            idx += 2;
        }
        if idx < chunk.len() {
            self.carry = Some(chunk[idx]);
        }
        &self.scratch
    }
}

/// HTTP streaming TTS client targeting the local TTS gateway (`cosyvoice-tts`).
#[derive(Clone)]
pub struct TtsClient {
    http: reqwest::Client,
    base_url: String,
    app_secret: String,
}

impl TtsClient {
    pub fn new(http: reqwest::Client, base_url: String, app_secret: String) -> Self {
        Self {
            http,
            base_url,
            app_secret,
        }
    }

    /// Sends a short, non-contending warmup request (`max_chunks=1`, `skip_if_busy=true`) to the
    /// local TTS gateway to wake the GPU from idle power states without ever blocking a real turn.
    pub async fn warmup_cosyvoice(
        &self,
        voice_id: &str,
        cancel: &CancellationToken,
    ) -> Result<(String, u64), String> {
        let route = resolve_voice_route(voice_id);
        let speaker = match route {
            TtsVoiceRoute::CosyVoice2 { speaker } => speaker,
            TtsVoiceRoute::EdgeTts { .. } => return Ok(("edge-skip".to_string(), 0)),
        };
        if cancel.is_cancelled() {
            return Ok((format!("{}-cancelled", speaker), 0));
        }
        let started = Instant::now();
        let url = format!("{}/tts", self.base_url.trim_end_matches('/'));
        let payload = serde_json::json!({
            "text": "你好。",
            "voice": speaker,
            "format": "pcm",
            "speed": 1.0,
            "max_chunks": 1,
            "skip_if_busy": true,
        });
        let mut req = self
            .http
            .post(&url)
            .timeout(std::time::Duration::from_secs(5))
            .json(&payload);
        if !self.app_secret.is_empty() {
            req = req.header("Authorization", format!("Bearer {}", self.app_secret));
        }
        let resp = tokio::select! {
            _ = cancel.cancelled() => return Ok((format!("{}-cancelled", speaker), started.elapsed().as_millis() as u64)),
            r = req.send() => r.map_err(|e| format!("TTS warmup request failed: {}", e))?,
        };
        if !resp.status().is_success() {
            return Err(format!("TTS warmup HTTP {}", resp.status()));
        }
        let mut stream = resp.bytes_stream();
        while let Some(chunk_res) = tokio::select! {
            _ = cancel.cancelled() => None,
            c = stream.next() => c,
        } {
            let chunk = chunk_res.map_err(|e| format!("TTS warmup stream error: {}", e))?;
            if !chunk.is_empty() {
                break;
            }
        }
        Ok((speaker, started.elapsed().as_millis() as u64))
    }

    /// Synthesizes a single speech clause and streams 24kHz PCM directly into `sink`.
    #[allow(clippy::too_many_arguments)]
    pub async fn stream_clause<S: PcmAudioSink>(
        &self,
        voice_id: &str,
        speed: f32,
        text: &str,
        sink: &S,
        cancel: &CancellationToken,
        turn_start: Instant,
        first_audio_ms: &Arc<AtomicU64>,
    ) -> Result<(), String> {
        let route = resolve_voice_route(voice_id);
        let url = format!("{}/tts", self.base_url.trim_end_matches('/'));
        let payload = serde_json::json!({
            "text": text,
            "voice": route.speaker_name(),
            "format": route.format(),
            "speed": speed,
        });

        let mut req = self.http.post(&url).json(&payload);
        if !self.app_secret.is_empty() {
            req = req.header("Authorization", format!("Bearer {}", self.app_secret));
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

        match route {
            TtsVoiceRoute::EdgeTts { .. } => {
                let mp3_bytes = tokio::select! {
                    _ = cancel.cancelled() => return Ok(()),
                    b = resp.bytes() => b.map_err(|e| format!("Edge TTS read error: {}", e))?,
                };
                let pcm_bytes = decode_mp3_to_pcm24k(&mp3_bytes, cancel).await?;
                if cancel.is_cancelled() {
                    return Ok(());
                }
                let mut decoder = PcmByteDecoder::with_capacity(pcm_bytes.len() / 2);
                let samples = decoder.decode_chunk(&pcm_bytes);
                if !samples.is_empty() {
                    record_first_audio_ms(first_audio_ms, turn_start);
                    sink.push_pcm24k(samples);
                }
                Ok(())
            }
            TtsVoiceRoute::CosyVoice2 { .. } => {
                let mut byte_stream = resp.bytes_stream();
                let mut decoder = PcmByteDecoder::default();

                while let Some(chunk_res) = tokio::select! {
                    _ = cancel.cancelled() => None,
                    c = byte_stream.next() => c,
                } {
                    let chunk = chunk_res.map_err(|e| format!("CosyVoice2 stream error: {}", e))?;
                    let samples = decoder.decode_chunk(&chunk);
                    if !samples.is_empty() {
                        record_first_audio_ms(first_audio_ms, turn_start);
                        sink.push_pcm24k(samples);
                    }
                }
                Ok(())
            }
        }
    }

    /// Streams raw LLM text deltas directly into CosyVoice2's native bi-directional
    /// WebSocket generator (`/ws/tts`), eliminating mechanical client-side clause splitting.
    #[allow(clippy::too_many_arguments)]
    pub async fn stream_bistream<S: PcmAudioSink>(
        &self,
        voice_id: &str,
        speed: f32,
        mut text_rx: mpsc::Receiver<String>,
        sink: &S,
        cancel: &CancellationToken,
        turn_start: Instant,
        first_audio_ms: &Arc<AtomicU64>,
    ) -> Result<(), String> {
        let route = resolve_voice_route(voice_id);
        let speaker = route.speaker_name().to_string();
        let ws_base = self
            .base_url
            .trim_end_matches('/')
            .replacen("https://", "wss://", 1)
            .replacen("http://", "ws://", 1);
        let ws_url = format!("{}/ws/tts", ws_base);

        let mut req = ws_url
            .into_client_request()
            .map_err(|e| format!("TTS WS request build failed: {}", e))?;
        if !self.app_secret.is_empty() {
            let val = format!("Bearer {}", self.app_secret)
                .parse()
                .map_err(|e| format!("TTS WS auth header invalid: {}", e))?;
            req.headers_mut().insert("Authorization", val);
        }

        let (ws_stream, _) = tokio::select! {
            _ = cancel.cancelled() => return Ok(()),
            res = tokio_tungstenite::connect_async(req) => {
                res.map_err(|e| format!("TTS WS connect failed: {}", e))?
            }
        };

        let (mut ws_tx, mut ws_rx) = ws_stream.split();
        let init = serde_json::json!({
            "voice": speaker,
            "speed": speed,
        });
        ws_tx
            .send(WsMessage::Text(init.to_string().into()))
            .await
            .map_err(|e| format!("TTS WS init send failed: {}", e))?;

        let send_cancel = cancel.clone();
        let send_task = tokio::spawn(async move {
            while let Some(chunk) = tokio::select! {
                _ = send_cancel.cancelled() => None,
                c = text_rx.recv() => c,
            } {
                let cleaned = clean_token_for_tts(&chunk);
                if cleaned.is_empty() {
                    continue;
                }
                let frame = serde_json::json!({ "text": cleaned });
                if ws_tx
                    .send(WsMessage::Text(frame.to_string().into()))
                    .await
                    .is_err()
                {
                    return;
                }
            }
            if !send_cancel.is_cancelled() {
                let _ = ws_tx.send(WsMessage::Text(r#"{"eof":true}"#.into())).await;
                let _ = ws_tx.flush().await;
                // Do NOT send a WebSocket Close frame immediately after eof:
                // RFC 6455 peers tear down the socket upon receiving Close, which would
                // drop all PCM chunks decoded by CosyVoice2 after the LLM finishes.
                // Keep ws_tx alive until either the server closes ws_rx (aborting this
                // task) or the turn is cancelled.
                send_cancel.cancelled().await;
            }
            let _ = ws_tx.close().await;
        });

        let mut decoder = PcmByteDecoder::default();
        let mut recv_err: Option<String> = None;
        loop {
            let next_msg = tokio::select! {
                _ = cancel.cancelled() => break,
                r = tokio::time::timeout(WS_READ_TIMEOUT, ws_rx.next()) => r,
            };
            let msg_res = match next_msg {
                Ok(Some(m)) => m,
                Ok(None) => break,
                Err(_) => {
                    recv_err = Some("TTS WS read timeout".to_string());
                    break;
                }
            };
            match msg_res {
                Ok(WsMessage::Binary(bin)) => {
                    let samples = decoder.decode_chunk(&bin);
                    if !samples.is_empty() {
                        record_first_audio_ms(first_audio_ms, turn_start);
                        sink.push_pcm24k(samples);
                    }
                }
                Ok(WsMessage::Close(_)) => break,
                Ok(_) => {}
                Err(e) => {
                    recv_err = Some(format!("TTS WS stream error: {}", e));
                    break;
                }
            }
        }

        send_task.abort();
        if let Some(err) = recv_err {
            if !cancel.is_cancelled() {
                return Err(err);
            }
        }
        Ok(())
    }
}

#[inline]
fn record_first_audio_ms(first_audio_ms: &Arc<AtomicU64>, turn_start: Instant) {
    let _ = first_audio_ms.compare_exchange(
        0,
        turn_start.elapsed().as_millis() as u64,
        Ordering::Relaxed,
        Ordering::Relaxed,
    );
}

async fn decode_mp3_to_pcm24k(mp3: &[u8], cancel: &CancellationToken) -> Result<Vec<u8>, String> {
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
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("ffmpeg spawn failed: {}", e))?;

    if let Some(mut stdin) = child.stdin.take() {
        tokio::select! {
            _ = cancel.cancelled() => return Ok(Vec::new()),
            res = stdin.write_all(mp3) => {
                res.map_err(|e| format!("ffmpeg stdin error: {}", e))?;
            }
        }
    }
    let output = tokio::select! {
        _ = cancel.cancelled() => return Ok(Vec::new()),
        res = child.wait_with_output() => {
            res.map_err(|e| format!("ffmpeg wait failed: {}", e))?
        }
    };
    if !output.status.success() {
        return Err(format!(
            "ffmpeg decode failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_voice_id_defaults_to_cosyvoice_my_voice() {
        assert_eq!(normalize_voice_id(""), "local:cosyvoice2:my_voice");
        assert_eq!(normalize_voice_id("   "), "local:cosyvoice2:my_voice");
        assert_eq!(
            normalize_voice_id(" local:cosyvoice2:speaker_a "),
            "local:cosyvoice2:speaker_a"
        );
    }

    #[test]
    fn resolve_voice_route_distinguishes_cosyvoice2_and_edge_tts() {
        assert_eq!(
            resolve_voice_route("local:cosyvoice2:my_voice"),
            TtsVoiceRoute::CosyVoice2 {
                speaker: "my_voice".to_string()
            }
        );
        assert_eq!(
            resolve_voice_route("local:edge-tts:zh-CN-XiaoxiaoNeural"),
            TtsVoiceRoute::EdgeTts {
                voice: "zh-CN-XiaoxiaoNeural".to_string()
            }
        );
        assert_eq!(
            resolve_voice_route("zh-CN-YunxiNeural"),
            TtsVoiceRoute::EdgeTts {
                voice: "zh-CN-YunxiNeural".to_string()
            }
        );
        assert_eq!(resolve_voice_route("local:cosyvoice2:my_voice").format(), "pcm");
        assert_eq!(resolve_voice_route("zh-CN-YunxiNeural").format(), "mp3");
    }

    #[test]
    fn clean_text_for_tts_strips_markdown_symbols_and_trims() {
        assert_eq!(
            clean_text_for_tts("  ### **你好**，`世界`~>|测试|  "),
            "你好，世界测试"
        );
        assert_eq!(clean_text_for_tts("***```###"), "");
    }

    #[test]
    fn clean_token_for_tts_preserves_interword_spaces_for_bistream() {
        assert_eq!(clean_token_for_tts(" world"), " world");
        assert_eq!(clean_token_for_tts(" **hello** "), " hello ");
        assert_eq!(clean_token_for_tts(" "), " ");
        assert_eq!(clean_token_for_tts("***"), "");
    }

    #[test]
    fn pcm_byte_decoder_handles_odd_chunk_boundaries_without_dropping_bytes() {
        let samples = [0x0102i16, -12345i16, 32767i16, -32768i16];
        let mut raw = Vec::new();
        for s in samples {
            raw.extend_from_slice(&s.to_le_bytes());
        }

        let mut dec = PcmByteDecoder::with_capacity(4);
        let mut out = Vec::new();
        // Split across odd byte lengths: 1, 2, 3, 2
        out.extend_from_slice(dec.decode_chunk(&raw[0..1]));
        out.extend_from_slice(dec.decode_chunk(&raw[1..3]));
        out.extend_from_slice(dec.decode_chunk(&raw[3..6]));
        out.extend_from_slice(dec.decode_chunk(&raw[6..8]));
        assert_eq!(out, samples);
    }

    struct VecSink(std::sync::Mutex<Vec<i16>>);
    impl PcmAudioSink for VecSink {
        fn push_pcm24k(&self, samples: &[i16]) {
            self.0.lock().unwrap().extend_from_slice(samples);
        }
    }

    #[tokio::test]
    async fn stream_bistream_receives_audio_produced_after_eof_without_premature_close() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            // 1. Read init
            let init = ws.next().await.unwrap().unwrap();
            assert!(init.is_text());
            // 2. Read text + eof
            let mut saw_eof = false;
            while let Some(Ok(msg)) = ws.next().await {
                if let WsMessage::Text(t) = msg {
                    if t.contains("\"eof\":true") {
                        saw_eof = true;
                        break;
                    }
                } else if let WsMessage::Close(_) = msg {
                    panic!("client sent premature WebSocket Close before receiving audio");
                }
            }
            assert!(saw_eof);
            // 3. Simulate CosyVoice2 decoding audio AFTER LLM eof
            tokio::time::sleep(std::time::Duration::from_millis(80)).await;
            let samples: [i16; 4] = [100, -200, 300, -400];
            let mut pcm = Vec::new();
            for s in samples {
                pcm.extend_from_slice(&s.to_le_bytes());
            }
            ws.send(WsMessage::Binary(pcm.into())).await.unwrap();
            ws.close(None).await.unwrap();
        });

        let client = TtsClient::new(
            reqwest::Client::new(),
            format!("http://{}", addr),
            String::new(),
        );
        let (tx, rx) = mpsc::channel(8);
        tx.send("你好世界".to_string()).await.unwrap();
        drop(tx);

        let sink = VecSink(std::sync::Mutex::new(Vec::new()));
        let cancel = CancellationToken::new();
        let first_audio_ms = Arc::new(AtomicU64::new(0));
        let turn_start = Instant::now();

        client
            .stream_bistream(
                "local:cosyvoice2:my_voice",
                1.0,
                rx,
                &sink,
                &cancel,
                turn_start,
                &first_audio_ms,
            )
            .await
            .unwrap();

        server.await.unwrap();
        assert_eq!(*sink.0.lock().unwrap(), vec![100, -200, 300, -400]);
        assert!(first_audio_ms.load(Ordering::Relaxed) >= 50);
    }
}
