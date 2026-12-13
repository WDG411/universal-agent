//! LiveKit signaling and 24 kHz PCM audio frame bridge adapter for `voice-media`.
//!
//! Pure Rust standard library implementation (zero external crate dependencies):
//! - `LiveKitRoomConfig`: validated LiveKit room/signaling endpoint configuration.
//! - `HttpLiveKitBridge`: `MediaTransport` implementation forwarding DataChannel
//!   JSON signaling and 24 kHz mono s16le PCM audio frames over HTTP/1.1 (`TcpStream`).
//! - `AudioFramePump`: fixed-frame 24 kHz downlink queue with raised-cosine `FadeEnvelope`
//!   support for click-free `SoftPause`, `ResumePlayback`, and `HardCancel`.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::audio::{
    pcm_i16_to_s16le_bytes, pcm_s16le_bytes_to_i16, EnvelopeState, FadeEnvelope,
    DEFAULT_FADE_MS, DEFAULT_FRAME_SAMPLES_24K, OUTPUT_SAMPLE_RATE_HZ,
};
use crate::session::{MediaTransport, VoiceError};
use crate::signaling::VoiceSignalingEvent;

/// Configuration for connecting `voice-media` to a LiveKit room bridge endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveKitRoomConfig {
    pub ws_url: String,
    pub http_api_url: String,
    pub room_name: String,
    pub participant_identity: String,
    pub api_key: String,
    pub api_secret: String,
    pub output_sample_rate_hz: u32,
    pub connect_timeout_ms: u64,
    pub io_timeout_ms: u64,
}

impl Default for LiveKitRoomConfig {
    fn default() -> Self {
        Self {
            ws_url: String::from("ws://127.0.0.1:7880"),
            http_api_url: String::from("http://127.0.0.1:7880"),
            room_name: String::from("voice-room-default"),
            participant_identity: String::from("voice-media-agent"),
            api_key: String::new(),
            api_secret: String::new(),
            output_sample_rate_hz: OUTPUT_SAMPLE_RATE_HZ,
            connect_timeout_ms: 3_000,
            io_timeout_ms: 5_000,
        }
    }
}

impl LiveKitRoomConfig {
    /// Validates room identity, sample rate contract, and HTTP bridge URL.
    pub fn validate(&self) -> Result<(), VoiceError> {
        if self.room_name.trim().is_empty() {
            return Err(VoiceError::InvalidState(String::from(
                "LiveKit room_name must not be empty",
            )));
        }
        if self.participant_identity.trim().is_empty() {
            return Err(VoiceError::InvalidState(String::from(
                "LiveKit participant_identity must not be empty",
            )));
        }
        if self.output_sample_rate_hz != OUTPUT_SAMPLE_RATE_HZ {
            return Err(VoiceError::InvalidState(format!(
                "LiveKit output_sample_rate_hz must be {} Hz, got {}",
                OUTPUT_SAMPLE_RATE_HZ, self.output_sample_rate_hz
            )));
        }
        let _ = parse_http_endpoint(&self.http_api_url)?;
        Ok(())
    }
}

/// Pure-std HTTP/1.1 LiveKit signaling and audio track bridge implementing `MediaTransport`.
#[derive(Debug, Clone)]
pub struct HttpLiveKitBridge {
    config: LiveKitRoomConfig,
    published_audio_frames: u64,
    published_audio_bytes: u64,
    published_signaling_events: u64,
}

impl HttpLiveKitBridge {
    pub fn new(config: LiveKitRoomConfig) -> Result<Self, VoiceError> {
        config.validate()?;
        Ok(Self {
            config,
            published_audio_frames: 0,
            published_audio_bytes: 0,
            published_signaling_events: 0,
        })
    }

    pub fn config(&self) -> &LiveKitRoomConfig {
        &self.config
    }

    pub fn published_audio_frames(&self) -> u64 {
        self.published_audio_frames
    }

    pub fn published_audio_bytes(&self) -> u64 {
        self.published_audio_bytes
    }

    pub fn published_signaling_events(&self) -> u64 {
        self.published_signaling_events
    }

    /// Probes `GET /healthz` on the configured LiveKit HTTP bridge endpoint.
    pub fn health_check(&self) -> Result<(), VoiceError> {
        let (status, body) = self.http_request("GET", "/healthz", &[], &[])?;
        if status == 200 {
            Ok(())
        } else {
            Err(VoiceError::TransportFailed {
                code: String::from("LIVEKIT_UNHEALTHY"),
                message: format!("LiveKit healthz returned HTTP {}: {}", status, body),
            })
        }
    }

    fn http_request(
        &self,
        method: &str,
        path: &str,
        extra_headers: &[(&str, &str)],
        body: &[u8],
    ) -> Result<(u16, String), VoiceError> {
        let endpoint = parse_http_endpoint(&self.config.http_api_url)?;
        let full_path = join_http_path(&endpoint.base_path, path);

        let connect_timeout = Duration::from_millis(self.config.connect_timeout_ms.max(100));
        let io_timeout = Duration::from_millis(self.config.io_timeout_ms.max(100));

        let mut stream = connect_tcp(&endpoint.host, endpoint.port, connect_timeout)?;
        stream
            .set_read_timeout(Some(io_timeout))
            .map_err(|e| transport_err("LIVEKIT_IO_ERROR", e.to_string()))?;
        stream
            .set_write_timeout(Some(io_timeout))
            .map_err(|e| transport_err("LIVEKIT_IO_ERROR", e.to_string()))?;

        let mut req_buf = Vec::with_capacity(256 + body.len());
        req_buf.extend_from_slice(format!("{} {} HTTP/1.1\r\n", method, full_path).as_bytes());
        req_buf.extend_from_slice(format!("Host: {}\r\n", endpoint.host_header()).as_bytes());
        req_buf.extend_from_slice(b"Connection: close\r\n");
        if !self.config.api_key.is_empty() {
            req_buf.extend_from_slice(
                format!("X-LiveKit-Api-Key: {}\r\n", self.config.api_key).as_bytes(),
            );
        }
        for (name, value) in extra_headers {
            req_buf.extend_from_slice(name.as_bytes());
            req_buf.extend_from_slice(b": ");
            req_buf.extend_from_slice(value.as_bytes());
            req_buf.extend_from_slice(b"\r\n");
        }
        if !body.is_empty() || method != "GET" {
            req_buf.extend_from_slice(format!("Content-Length: {}\r\n", body.len()).as_bytes());
        }
        req_buf.extend_from_slice(b"\r\n");
        req_buf.extend_from_slice(body);

        stream
            .write_all(&req_buf)
            .map_err(|e| transport_err("LIVEKIT_WRITE_ERROR", e.to_string()))?;
        stream
            .flush()
            .map_err(|e| transport_err("LIVEKIT_WRITE_ERROR", e.to_string()))?;

        let mut reader = BufReader::new(stream);
        let mut status_line = String::new();
        let n = reader
            .read_line(&mut status_line)
            .map_err(|e| transport_err("LIVEKIT_READ_ERROR", e.to_string()))?;
        if n == 0 {
            return Err(transport_err(
                "LIVEKIT_PROTOCOL_ERROR",
                String::from("empty HTTP response from LiveKit bridge"),
            ));
        }
        let status = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u16>().ok())
            .ok_or_else(|| {
                transport_err(
                    "LIVEKIT_PROTOCOL_ERROR",
                    format!("invalid HTTP status line '{}'", status_line.trim()),
                )
            })?;

        let mut content_len: Option<usize> = None;
        loop {
            let mut line = String::new();
            let read_len = reader
                .read_line(&mut line)
                .map_err(|e| transport_err("LIVEKIT_READ_ERROR", e.to_string()))?;
            if read_len == 0 || line == "\r\n" || line == "\n" {
                break;
            }
            if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                content_len = rest.trim().parse::<usize>().ok();
            }
        }

        let mut resp_body = Vec::new();
        if let Some(len) = content_len {
            let capped = len.min(64 * 1024);
            resp_body.resize(capped, 0);
            if capped > 0 {
                reader
                    .read_exact(&mut resp_body)
                    .map_err(|e| transport_err("LIVEKIT_READ_ERROR", e.to_string()))?;
            }
        } else {
            let mut limited = reader.take(64 * 1024);
            limited
                .read_to_end(&mut resp_body)
                .map_err(|e| transport_err("LIVEKIT_READ_ERROR", e.to_string()))?;
        }

        Ok((status, String::from_utf8_lossy(&resp_body).trim().to_string()))
    }
}

impl MediaTransport for HttpLiveKitBridge {
    fn publish_audio_24k(&mut self, pcm_24k: &[i16]) -> Result<(), VoiceError> {
        if pcm_24k.is_empty() {
            return Ok(());
        }
        let pcm_bytes = pcm_i16_to_s16le_bytes(pcm_24k);
        let path = format!("/livekit/room/{}/audio", self.config.room_name);
        let rate_str = self.config.output_sample_rate_hz.to_string();
        let headers = [
            ("Content-Type", "application/octet-stream"),
            ("X-LiveKit-Room", self.config.room_name.as_str()),
            (
                "X-LiveKit-Participant",
                self.config.participant_identity.as_str(),
            ),
            ("X-Audio-Sample-Rate", rate_str.as_str()),
            ("X-Audio-Format", "s16le"),
        ];

        let (status, body) = self.http_request("POST", &path, &headers, &pcm_bytes)?;
        if !(200..300).contains(&status) {
            return Err(VoiceError::TransportFailed {
                code: String::from("LIVEKIT_AUDIO_ERROR"),
                message: format!(
                    "LiveKit audio publish failed with HTTP {}: {}",
                    status, body
                ),
            });
        }

        self.published_audio_frames += 1;
        self.published_audio_bytes += pcm_bytes.len() as u64;
        Ok(())
    }

    fn publish_signaling(&mut self, event: &VoiceSignalingEvent) -> Result<(), VoiceError> {
        let event_json = event.to_json();
        let mut envelope = String::with_capacity(event_json.len() + 128);
        envelope.push_str("{\"room\":");
        push_json_string(&mut envelope, &self.config.room_name);
        envelope.push_str(",\"participant\":");
        push_json_string(&mut envelope, &self.config.participant_identity);
        envelope.push_str(",\"topic\":\"voice.signaling\",\"event\":");
        envelope.push_str(&event_json);
        envelope.push('}');

        let headers = [
            ("Content-Type", "application/json"),
            ("X-LiveKit-Room", self.config.room_name.as_str()),
            (
                "X-LiveKit-Participant",
                self.config.participant_identity.as_str(),
            ),
        ];

        let (status, body) = self.http_request(
            "POST",
            "/twirp/livekit.RoomService/SendData",
            &headers,
            envelope.as_bytes(),
        )?;
        if !(200..300).contains(&status) {
            return Err(VoiceError::TransportFailed {
                code: String::from("LIVEKIT_SIGNALING_ERROR"),
                message: format!(
                    "LiveKit signaling publish failed with HTTP {}: {}",
                    status, body
                ),
            });
        }

        self.published_signaling_events += 1;
        Ok(())
    }
}

/// Fixed-frame 24 kHz PCM downlink pump with smooth fade envelope control.
///
/// Buffers incoming 24 kHz mono PCM (either `i16` samples or raw `s16le` bytes),
/// slices into fixed 20 ms frames (480 samples by default), applies `FadeEnvelope`,
/// and pumps frames out to any `MediaTransport` (such as `HttpLiveKitBridge`).
#[derive(Debug, Clone)]
pub struct AudioFramePump {
    frame_samples: usize,
    queue: VecDeque<Vec<i16>>,
    partial_frame: Vec<i16>,
    envelope: FadeEnvelope,
    total_pumped_frames: u64,
}

impl AudioFramePump {
    pub fn new(sample_rate_hz: u32, frame_samples: usize) -> Self {
        let frame_len = frame_samples.max(1);
        Self {
            frame_samples: frame_len,
            queue: VecDeque::new(),
            partial_frame: Vec::with_capacity(frame_len),
            envelope: FadeEnvelope::new(sample_rate_hz, DEFAULT_FADE_MS),
            total_pumped_frames: 0,
        }
    }

    pub fn default_24k() -> Self {
        Self::new(OUTPUT_SAMPLE_RATE_HZ, DEFAULT_FRAME_SAMPLES_24K)
    }

    pub fn frame_samples(&self) -> usize {
        self.frame_samples
    }

    pub fn pending_frames(&self) -> usize {
        self.queue.len()
    }

    pub fn pending_partial_samples(&self) -> usize {
        self.partial_frame.len()
    }

    pub fn total_pumped_frames(&self) -> u64 {
        self.total_pumped_frames
    }

    pub fn envelope_state(&self) -> EnvelopeState {
        self.envelope.state()
    }

    /// Enqueues 24 kHz mono `i16` PCM samples, automatically slicing into fixed frames.
    pub fn enqueue_pcm_24k(&mut self, pcm_24k: &[i16]) {
        if pcm_24k.is_empty() {
            return;
        }
        let mut offset = 0usize;
        if !self.partial_frame.is_empty() {
            let need = self.frame_samples - self.partial_frame.len();
            let take = need.min(pcm_24k.len());
            self.partial_frame.extend_from_slice(&pcm_24k[..take]);
            offset += take;
            if self.partial_frame.len() == self.frame_samples {
                let frame = std::mem::replace(
                    &mut self.partial_frame,
                    Vec::with_capacity(self.frame_samples),
                );
                self.queue.push_back(frame);
            }
        }
        while offset + self.frame_samples <= pcm_24k.len() {
            self.queue
                .push_back(pcm_24k[offset..offset + self.frame_samples].to_vec());
            offset += self.frame_samples;
        }
        if offset < pcm_24k.len() {
            self.partial_frame.extend_from_slice(&pcm_24k[offset..]);
        }
    }

    /// Enqueues raw little-endian s16le 24 kHz PCM bytes.
    pub fn enqueue_s16le_bytes(&mut self, bytes: &[u8]) {
        let samples = pcm_s16le_bytes_to_i16(bytes);
        self.enqueue_pcm_24k(&samples);
    }

    /// Zero-pads any trailing partial frame so the tail of an utterance can be pumped cleanly.
    pub fn flush_partial_with_silence(&mut self) {
        if !self.partial_frame.is_empty() {
            self.partial_frame.resize(self.frame_samples, 0);
            let frame = std::mem::replace(
                &mut self.partial_frame,
                Vec::with_capacity(self.frame_samples),
            );
            self.queue.push_back(frame);
        }
    }

    /// Triggers a smooth 30 ms fade-out (`SoftPause`).
    pub fn trigger_soft_pause(&mut self, fade_ms: u32) {
        self.envelope.trigger_fade_out(fade_ms);
    }

    /// Triggers a smooth 30 ms fade-in (`ResumePlayback`).
    pub fn trigger_resume(&mut self, fade_ms: u32) {
        self.envelope.trigger_fade_in(fade_ms);
    }

    /// Resets envelope to unity gain for a brand-new assistant turn.
    pub fn reset_for_new_turn(&mut self) {
        self.queue.clear();
        self.partial_frame.clear();
        self.envelope.reset_normal();
    }

    /// Immediately mutes output and drops all queued downlink frames (`HardCancel`).
    pub fn hard_cancel(&mut self) {
        self.queue.clear();
        self.partial_frame.clear();
        self.envelope.mute_immediate();
    }

    /// Pumps a single queued 24 kHz frame through `FadeEnvelope` to `transport`.
    pub fn pump_next(&mut self, transport: &mut dyn MediaTransport) -> Result<bool, VoiceError> {
        if let Some(mut frame) = self.queue.pop_front() {
            self.envelope.apply_in_place(&mut frame);
            transport.publish_audio_24k(&frame)?;
            self.total_pumped_frames += 1;
            return Ok(true);
        }
        Ok(false)
    }

    /// Pumps all currently queued complete frames to `transport`, returning the count sent.
    pub fn pump_all(&mut self, transport: &mut dyn MediaTransport) -> Result<usize, VoiceError> {
        let mut sent = 0usize;
        while self.pump_next(transport)? {
            sent += 1;
        }
        Ok(sent)
    }
}

// ============================================================================
// Internal HTTP Endpoint Parsing Helpers
// ============================================================================

struct HttpEndpoint {
    host: String,
    port: u16,
    base_path: String,
}

impl HttpEndpoint {
    fn host_header(&self) -> String {
        if self.port == 80 {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

fn parse_http_endpoint(raw: &str) -> Result<HttpEndpoint, VoiceError> {
    let trimmed = raw.trim();
    let rest = trimmed.strip_prefix("http://").ok_or_else(|| {
        VoiceError::InvalidState(format!(
            "http_api_url must start with http://, got '{}'",
            raw
        ))
    })?;

    let (authority, base_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].trim_end_matches('/').to_string()),
        None => (rest, String::new()),
    };

    if authority.is_empty() {
        return Err(VoiceError::InvalidState(format!(
            "empty host in http_api_url '{}'",
            raw
        )));
    }

    let (host, port) = match authority.rfind(':') {
        Some(colon) => {
            let h = authority[..colon].to_string();
            let p = authority[colon + 1..].parse::<u16>().map_err(|_| {
                VoiceError::InvalidState(format!("invalid port in http_api_url '{}'", raw))
            })?;
            (h, p)
        }
        None => (authority.to_string(), 80),
    };

    if host.is_empty() {
        return Err(VoiceError::InvalidState(format!(
            "empty host in http_api_url '{}'",
            raw
        )));
    }

    Ok(HttpEndpoint {
        host,
        port,
        base_path,
    })
}

fn join_http_path(base: &str, suffix: &str) -> String {
    let b = base.trim_end_matches('/');
    let s = suffix.trim_start_matches('/');
    if b.is_empty() {
        format!("/{}", s)
    } else {
        format!("{}/{}", b, s)
    }
}

fn connect_tcp(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, VoiceError> {
    let addrs = (host, port)
        .to_socket_addrs()
        .map_err(|e| transport_err("LIVEKIT_RESOLVE_ERROR", e.to_string()))?;
    let mut last_err = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(stream) => return Ok(stream),
            Err(e) => last_err = Some(e),
        }
    }
    match last_err {
        Some(e) => Err(transport_err("LIVEKIT_CONNECT_ERROR", e.to_string())),
        None => Err(transport_err(
            "LIVEKIT_CONNECT_ERROR",
            format!("no socket address resolved for {}:{}", host, port),
        )),
    }
}

fn transport_err(code: &str, message: String) -> VoiceError {
    VoiceError::TransportFailed {
        code: code.to_string(),
        message,
    }
}

fn push_json_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signaling::SignalingPayload;
    use std::net::TcpListener;
    use std::thread;

    struct Captured {
        method: String,
        path: String,
        headers: String,
        body: Vec<u8>,
    }

    fn read_http_req(stream: &mut TcpStream) -> Captured {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut req_line = String::new();
        reader.read_line(&mut req_line).unwrap();
        let mut parts = req_line.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let path = parts.next().unwrap_or("").to_string();

        let mut headers = String::new();
        let mut content_len: usize = 0;
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).unwrap();
            if n == 0 {
                break;
            }
            if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                content_len = rest.trim().parse().unwrap_or(0);
            }
            headers.push_str(&line);
            if line == "\r\n" || line == "\n" {
                break;
            }
        }

        let mut body = vec![0u8; content_len];
        if content_len > 0 {
            reader.read_exact(&mut body).unwrap();
        }
        Captured {
            method,
            path,
            headers,
            body,
        }
    }

    #[test]
    fn http_livekit_bridge_publishes_signaling_and_audio_frames_over_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            // 1. GET /healthz
            let (mut s0, _) = listener.accept().unwrap();
            let r0 = read_http_req(&mut s0);
            assert_eq!(r0.method, "GET");
            assert_eq!(r0.path, "/healthz");
            s0.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                .unwrap();

            // 2. POST /twirp/livekit.RoomService/SendData
            let (mut s1, _) = listener.accept().unwrap();
            let r1 = read_http_req(&mut s1);
            assert_eq!(r1.method, "POST");
            assert_eq!(r1.path, "/twirp/livekit.RoomService/SendData");
            assert!(r1.headers.contains("X-LiveKit-Room: room-alpha"));
            let body1 = String::from_utf8_lossy(&r1.body);
            assert!(body1.contains("\"topic\":\"voice.signaling\""));
            assert!(body1.contains("\"session_ready\""));
            s1.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
                .unwrap();

            // 3. POST /livekit/room/room-alpha/audio (2 frames from AudioFramePump)
            let mut total_pcm_bytes = 0usize;
            for _ in 0..2 {
                let (mut s_aud, _) = listener.accept().unwrap();
                let r_aud = read_http_req(&mut s_aud);
                assert_eq!(r_aud.method, "POST");
                assert_eq!(r_aud.path, "/livekit/room/room-alpha/audio");
                assert!(r_aud.headers.contains("X-Audio-Sample-Rate: 24000"));
                assert!(r_aud.headers.contains("X-Audio-Format: s16le"));
                assert_eq!(r_aud.body.len(), DEFAULT_FRAME_SAMPLES_24K * 2);
                total_pcm_bytes += r_aud.body.len();
                s_aud
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                    .unwrap();
            }
            assert_eq!(total_pcm_bytes, DEFAULT_FRAME_SAMPLES_24K * 2 * 2);

            // 4. Upstream 503 failure
            let (mut s_err, _) = listener.accept().unwrap();
            let _ = read_http_req(&mut s_err);
            s_err
                .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\n\r\nbusy")
                .unwrap();
        });

        let cfg = LiveKitRoomConfig {
            http_api_url: format!("http://{}", addr),
            room_name: String::from("room-alpha"),
            participant_identity: String::from("agent-01"),
            api_key: String::from("lk-key"),
            ..LiveKitRoomConfig::default()
        };
        let mut bridge = HttpLiveKitBridge::new(cfg).unwrap();
        bridge.health_check().unwrap();

        let ready = VoiceSignalingEvent::new(
            1,
            1_700_000_000_000,
            SignalingPayload::SessionReady {
                session_id: String::from("sess-1"),
                output_sample_rate: OUTPUT_SAMPLE_RATE_HZ,
            },
        );
        bridge.publish_signaling(&ready).unwrap();
        assert_eq!(bridge.published_signaling_events(), 1);

        let mut pump = AudioFramePump::default_24k();
        let pcm = vec![10_000i16; DEFAULT_FRAME_SAMPLES_24K + 120];
        pump.enqueue_pcm_24k(&pcm);
        assert_eq!(pump.pending_frames(), 1);
        assert_eq!(pump.pending_partial_samples(), 120);
        pump.flush_partial_with_silence();
        assert_eq!(pump.pending_frames(), 2);

        let sent = pump.pump_all(&mut bridge).unwrap();
        assert_eq!(sent, 2);
        assert_eq!(pump.total_pumped_frames(), 2);
        assert_eq!(bridge.published_audio_frames(), 2);
        assert_eq!(
            bridge.published_audio_bytes(),
            (DEFAULT_FRAME_SAMPLES_24K * 2 * 2) as u64
        );

        // 503 error must propagate explicitly as TransportFailed
        let err = bridge.publish_signaling(&ready).unwrap_err();
        assert!(matches!(
            err,
            VoiceError::TransportFailed { ref code, .. } if code == "LIVEKIT_SIGNALING_ERROR"
        ));

        server.join().unwrap();
    }

    #[test]
    fn audio_frame_pump_supports_soft_pause_and_hard_cancel() {
        struct RecordingTransport {
            frames: Vec<Vec<i16>>,
        }
        impl MediaTransport for RecordingTransport {
            fn publish_audio_24k(&mut self, pcm_24k: &[i16]) -> Result<(), VoiceError> {
                self.frames.push(pcm_24k.to_vec());
                Ok(())
            }
            fn publish_signaling(&mut self, _event: &VoiceSignalingEvent) -> Result<(), VoiceError> {
                Ok(())
            }
        }

        let mut pump = AudioFramePump::default_24k();
        let mut transport = RecordingTransport { frames: Vec::new() };

        pump.enqueue_pcm_24k(&vec![20_000i16; DEFAULT_FRAME_SAMPLES_24K * 3]);
        pump.trigger_soft_pause(30);
        assert!(pump.pump_next(&mut transport).unwrap());
        assert_eq!(transport.frames.len(), 1);
        // After 20ms of a 30ms fade-out, tail sample must be lower than head sample.
        assert!(transport.frames[0][479] < transport.frames[0][0]);

        pump.hard_cancel();
        assert_eq!(pump.pending_frames(), 0);
        assert_eq!(pump.envelope_state(), EnvelopeState::Muted);
        assert!(!pump.pump_next(&mut transport).unwrap());
    }
}
