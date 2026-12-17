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
                stream_mp3_response_to_pcm24k(
                    resp.bytes_stream(),
                    sink,
                    cancel,
                    turn_start,
                    first_audio_ms,
                )
                .await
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

async fn stream_mp3_response_to_pcm24k<St, S, B>(
    mut byte_stream: St,
    sink: &S,
    cancel: &CancellationToken,
    turn_start: Instant,
    first_audio_ms: &Arc<AtomicU64>,
) -> Result<(), String>
where
    St: futures_util::Stream<Item = Result<B, reqwest::Error>> + Unpin,
    B: AsRef<[u8]>,
    S: PcmAudioSink,
{
    let mut child = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "mp3",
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

    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "ffmpeg stdin unavailable".to_string())?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "ffmpeg stdout unavailable".to_string())?;

    let writer_cancel = cancel.clone();
    let write_fut = async move {
        while let Some(chunk_res) = tokio::select! {
            _ = writer_cancel.cancelled() => None,
            c = byte_stream.next() => c,
        } {
            let chunk = chunk_res.map_err(|e| format!("Edge TTS stream error: {}", e))?;
            let slice = chunk.as_ref();
            if slice.is_empty() {
                continue;
            }
            tokio::select! {
                _ = writer_cancel.cancelled() => break,
                res = stdin.write_all(slice) => {
                    res.map_err(|e| format!("ffmpeg stdin write error: {}", e))?;
                }
            }
        }
        let _ = stdin.shutdown().await;
        drop(stdin);
        Ok::<(), String>(())
    };

    let read_fut = async {
        let mut decoder = PcmByteDecoder::with_capacity(2048);
        let mut buf = [0u8; 4096];
        loop {
            let n = tokio::select! {
                _ = cancel.cancelled() => break,
                res = tokio::io::AsyncReadExt::read(&mut stdout, &mut buf) => {
                    res.map_err(|e| format!("ffmpeg stdout read error: {}", e))?
                }
            };
            if n == 0 {
                break;
            }
            let samples = decoder.decode_chunk(&buf[..n]);
            if !samples.is_empty() {
                record_first_audio_ms(first_audio_ms, turn_start);
                sink.push_pcm24k(samples);
            }
        }
        Ok::<(), String>(())
    };

    let (write_res, read_res) = tokio::join!(write_fut, read_fut);
    if cancel.is_cancelled() {
        let _ = child.kill().await;
        return Ok(());
    }
    let output = child
        .wait_with_output()
        .await
        .map_err(|e| format!("ffmpeg wait failed: {}", e))?;
    write_res?;
    read_res?;
    if !output.status.success() {
        return Err(format!(
            "ffmpeg stream decode failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "tts_client_tests.rs"]
mod tests;
