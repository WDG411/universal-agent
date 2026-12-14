//! MinIO S3 REST prompt store & CosyVoice2-0.5B streaming 24 kHz PCM HTTP adapters.

use crate::http_client::{HttpClient, HttpClientConfig, HttpError, HttpRequest};
use crate::json_lite::push_json_string;
use crate::voice_bridge::{
    AudioChunk, CancellationToken, CosyVoice2Client, MinioPromptStore, PcmFormat,
    SpeakerPromptFeatures, TtsError, COSYVOICE2_CHANNELS, COSYVOICE2_DEFAULT_ENDPOINT,
    COSYVOICE2_SAMPLE_RATE_HZ,
};

// ============================================================================
// 1. CosyVoice2-0.5B (:19880) Streaming 24kHz PCM HTTP Adapter
// ============================================================================

/// Configuration for `CosyVoice2HttpClient`.
#[derive(Debug, Clone)]
pub struct CosyVoice2HttpConfig {
    pub endpoint: String,
    pub synthesize_path: String,
    /// Streaming PCM chunk read size in bytes (must be even for s16le; default 960 = 20ms @ 24kHz).
    pub pcm_chunk_bytes: usize,
    pub http_config: HttpClientConfig,
}

impl Default for CosyVoice2HttpConfig {
    fn default() -> Self {
        Self {
            endpoint: String::from(COSYVOICE2_DEFAULT_ENDPOINT),
            synthesize_path: String::from("/tts"),
            pcm_chunk_bytes: 960,
            http_config: HttpClientConfig::default(),
        }
    }
}

/// Production HTTP streaming client for local Dell G15 `cosyvoice-tts.service` (`:19880`).
///
/// Strict reliability contract:
/// - Always requests native 24 kHz mono s16le PCM.
/// - Any non-200 HTTP status, empty PCM stream, or network/protocol failure explicitly
///   returns `Err(TtsError::Unavailable(_))` with ZERO silent cross-voice/engine fallback.
#[derive(Debug, Clone)]
pub struct CosyVoice2HttpClient {
    config: CosyVoice2HttpConfig,
    http: HttpClient,
}

impl CosyVoice2HttpClient {
    pub fn new(config: CosyVoice2HttpConfig) -> Self {
        let http = HttpClient::new(config.http_config);
        Self { config, http }
    }

    pub fn synthesize_url(&self) -> String {
        let base = self.config.endpoint.trim_end_matches('/');
        let path = self.config.synthesize_path.trim_start_matches('/');
        format!("{}/{}", base, path)
    }

    fn build_request_json(
        &self,
        speaker: &SpeakerPromptFeatures,
        text_deltas: &[String],
    ) -> String {
        let joined = text_deltas.join("");
        let mut out = String::with_capacity(256 + joined.len());
        out.push_str("{\"voice_id\":");
        push_json_string(&mut out, &speaker.voice_id);
        out.push_str(",\"prompt_text\":");
        push_json_string(&mut out, &speaker.prompt_text);
        out.push_str(",\"minio_object_key\":");
        push_json_string(&mut out, &speaker.minio_object_key);
        out.push_str(",\"sample_rate\":");
        out.push_str(&COSYVOICE2_SAMPLE_RATE_HZ.to_string());
        out.push_str(",\"channels\":");
        out.push_str(&COSYVOICE2_CHANNELS.to_string());
        out.push_str(",\"format\":\"pcm_s16le\",\"text\":");
        push_json_string(&mut out, &joined);
        out.push_str(",\"text_deltas\":[");
        for (i, d) in text_deltas.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_json_string(&mut out, d);
        }
        out.push_str("]}");
        out
    }
}

impl CosyVoice2Client for CosyVoice2HttpClient {
    fn endpoint(&self) -> &str {
        &self.config.endpoint
    }

    fn stream_synthesize(
        &self,
        speaker: &SpeakerPromptFeatures,
        text_deltas: &[String],
        cancel: &CancellationToken,
        on_chunk: &mut dyn FnMut(AudioChunk),
    ) -> Result<(), TtsError> {
        if cancel.is_cancelled() {
            return Err(TtsError::Cancelled);
        }

        let has_non_empty = text_deltas.iter().any(|d| !d.trim().is_empty());
        if !has_non_empty {
            return Err(TtsError::Unavailable(String::from(
                "empty text_deltas passed to CosyVoice2HttpClient",
            )));
        }

        let body_json = self.build_request_json(speaker, text_deltas);
        let req = HttpRequest::post(self.synthesize_url(), body_json.into_bytes())
            .with_header("Content-Type", "application/json")
            .with_header("Accept", "audio/pcm");

        let read_chunk_size = (self.config.pcm_chunk_bytes.max(64)) & !1;
        let mut seq: u64 = 0;
        let mut carry_byte: Option<u8> = None;
        let mut contract_err: Option<TtsError> = None;

        let res = self.http.stream_binary_chunks(
            &req,
            read_chunk_size,
            Some(cancel.as_arc()),
            &mut |raw| {
                if cancel.is_cancelled() {
                    return Err(HttpError::Cancelled);
                }

                let mut bytes = Vec::with_capacity(raw.len() + 1);
                if let Some(prev) = carry_byte.take() {
                    bytes.push(prev);
                }
                bytes.extend_from_slice(raw);

                if bytes.len() % 2 == 1 {
                    carry_byte = bytes.pop();
                }

                if bytes.is_empty() {
                    return Ok(true);
                }

                let chunk = AudioChunk {
                    sample_rate_hz: COSYVOICE2_SAMPLE_RATE_HZ,
                    channels: COSYVOICE2_CHANNELS,
                    format: PcmFormat::S16Le,
                    pcm_bytes: bytes,
                    seq,
                    is_final: false,
                };
                if let Err(err) = chunk.validate_contract() {
                    contract_err = Some(err);
                    return Ok(false);
                }

                seq += 1;
                on_chunk(chunk);
                Ok(true)
            },
        );

        if cancel.is_cancelled() {
            return Err(TtsError::Cancelled);
        }
        if let Some(err) = contract_err {
            return Err(err);
        }

        match res {
            Ok(summary) => {
                if summary.status != 200 {
                    return Err(TtsError::Unavailable(format!(
                        "CosyVoice2 returned unexpected HTTP {}",
                        summary.status
                    )));
                }
                if carry_byte.is_some() {
                    return Err(TtsError::InvalidAudioContract(String::from(
                        "trailing odd byte in s16le PCM stream",
                    )));
                }
                if summary.total_bytes == 0 || seq == 0 {
                    return Err(TtsError::Unavailable(format!(
                        "CosyVoice2 returned empty PCM stream for voice '{}'",
                        speaker.voice_id
                    )));
                }
                Ok(())
            }
            Err(HttpError::Cancelled) => Err(TtsError::Cancelled),
            Err(HttpError::HttpStatus { status, body }) => Err(TtsError::Unavailable(format!(
                "CosyVoice2 HTTP {} for voice '{}': {}",
                status, speaker.voice_id, body
            ))),
            Err(err) => Err(TtsError::Unavailable(format!(
                "CosyVoice2 transport failure for voice '{}': {}",
                speaker.voice_id, err
            ))),
        }
    }
}

// ============================================================================
// 2. MinIO S3 REST Prompt Store Adapter
// ============================================================================

/// Configuration for `MinioHttpPromptStore`.
#[derive(Debug, Clone)]
pub struct MinioHttpConfig {
    pub endpoint: String,
    pub bucket: String,
    pub access_key: Option<String>,
    pub secret_key: Option<String>,
    pub http_config: HttpClientConfig,
}

impl Default for MinioHttpConfig {
    fn default() -> Self {
        Self {
            endpoint: String::from("http://127.0.0.1:9000"),
            bucket: String::from("voice-prompts"),
            access_key: None,
            secret_key: None,
            http_config: HttpClientConfig::default(),
        }
    }
}

/// Production MinIO S3 REST adapter for reading/writing pre-encoded speaker prompt features.
#[derive(Debug, Clone)]
pub struct MinioHttpPromptStore {
    config: MinioHttpConfig,
    http: HttpClient,
}

impl MinioHttpPromptStore {
    pub fn new(config: MinioHttpConfig) -> Self {
        let http = HttpClient::new(config.http_config);
        Self { config, http }
    }

    pub fn object_url(&self, key: &str) -> String {
        let base = self.config.endpoint.trim_end_matches('/');
        let bucket = self.config.bucket.trim_matches('/');
        let clean_key = key.trim_start_matches('/');
        format!("{}/{}/{}", base, bucket, clean_key)
    }

    fn apply_auth(&self, mut req: HttpRequest) -> HttpRequest {
        if let Some(ref ak) = self.config.access_key {
            if !ak.is_empty() {
                req = req.with_header("X-Minio-Access-Key", ak.clone());
                if let Some(ref sk) = self.config.secret_key {
                    req = req.with_header("Authorization", format!("Basic {}:{}", ak, sk));
                }
            }
        }
        req
    }
}

impl MinioPromptStore for MinioHttpPromptStore {
    fn get_object(&self, key: &str) -> Result<Option<Vec<u8>>, String> {
        let req = self.apply_auth(HttpRequest::get(self.object_url(key)));
        let resp = self.http.send(&req, None).map_err(|e| e.to_string())?;
        match resp.status {
            200 => Ok(Some(resp.body)),
            404 => Ok(None),
            code => Err(format!(
                "MinIO GET '{}' failed with HTTP {}: {}",
                key,
                code,
                resp.body_text_lossy()
            )),
        }
    }

    fn put_object(&self, key: &str, data: &[u8]) -> Result<(), String> {
        let req = self.apply_auth(
            HttpRequest::put(self.object_url(key), data.to_vec())
                .with_header("Content-Type", "application/octet-stream"),
        );
        let resp = self.http.send(&req, None).map_err(|e| e.to_string())?;
        if matches!(resp.status, 200 | 201 | 204) {
            Ok(())
        } else {
            Err(format!(
                "MinIO PUT '{}' failed with HTTP {}: {}",
                key,
                resp.status,
                resp.body_text_lossy()
            ))
        }
    }
}
