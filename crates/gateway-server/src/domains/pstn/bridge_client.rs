//! Internal HTTP adapter for `pstn-bridge` (:18203) and `voice-media` (:18201).
//!
//! Centralizes loopback URL construction, `X-Internal-Secret` authentication headers,
//! timeouts, and standardized error mapping so `domains/pstn/http.rs` stays focused on
//! request validation and orchestration.

use std::time::Duration;

use crate::http::HttpResponse;
use crate::infra::internal_http::{self, InternalHttpResponse};
use crate::json::{json_string, parse_json};

pub(crate) struct PstnInternalClient<'a> {
    bridge_base: &'a str,
    voice_media_base: &'a str,
    internal_secret: &'a str,
}

impl<'a> PstnInternalClient<'a> {
    pub(crate) fn new(
        bridge_base: &'a str,
        voice_media_base: &'a str,
        internal_secret: &'a str,
    ) -> Self {
        Self {
            bridge_base: bridge_base.trim_end_matches('/'),
            voice_media_base: voice_media_base.trim_end_matches('/'),
            internal_secret,
        }
    }

    pub(crate) async fn get_bridge_status(&self) -> Result<InternalHttpResponse, String> {
        let url = format!("{}/v1/status", self.bridge_base);
        internal_http::get_bytes(
            &url,
            &[("X-Internal-Secret", self.internal_secret)],
            Duration::from_secs(2),
        )
        .await
    }

    pub(crate) async fn post_bridge_raw(
        &self,
        path: &str,
        body: &str,
        timeout: Duration,
    ) -> Result<InternalHttpResponse, String> {
        let url = format!("{}{}", self.bridge_base, path);
        internal_http::post_bytes(
            &url,
            &[
                ("Content-Type", "application/json"),
                ("X-Internal-Secret", self.internal_secret),
            ],
            body.as_bytes(),
            timeout,
        )
        .await
    }

    pub(crate) async fn proxy_bridge_action(&self, path: &str, body: &str) -> HttpResponse {
        match self
            .post_bridge_raw(path, body, Duration::from_secs(4))
            .await
        {
            Ok(r) if r.is_success() => HttpResponse::json(200, r.text_lossy()),
            Ok(r) => HttpResponse::error(400, "PSTN_ACTION_FAILED", &r.text_lossy()),
            Err(e) => HttpResponse::error(503, "PSTN_BRIDGE_UNAVAILABLE", &e),
        }
    }

    pub(crate) async fn detect_driver_kind(&self) -> String {
        let url = format!("{}/healthz", self.bridge_base);
        if let Ok(r) = internal_http::get_bytes(&url, &[], Duration::from_secs(2)).await {
            if let Ok(v) = parse_json(&r.text_lossy()) {
                if let Some(d) = v.get_str("driver") {
                    return d.to_string();
                }
            }
        }
        "bluez_hfp".to_string()
    }

    pub(crate) async fn join_voice_media(
        &self,
        body: &str,
    ) -> Result<InternalHttpResponse, String> {
        let url = format!("{}/v1/sessions/join", self.voice_media_base);
        internal_http::post_bytes(
            &url,
            &[
                ("Content-Type", "application/json"),
                ("X-Internal-Secret", self.internal_secret),
            ],
            body.as_bytes(),
            Duration::from_secs(4),
        )
        .await
    }

    pub(crate) async fn transcribe_pcm_16k(
        &self,
        body: &str,
    ) -> Result<InternalHttpResponse, String> {
        let url = format!("{}/v1/asr/transcribe", self.voice_media_base);
        internal_http::post_bytes(
            &url,
            &[
                ("Content-Type", "application/json"),
                ("X-Internal-Secret", self.internal_secret),
            ],
            body.as_bytes(),
            Duration::from_secs(10),
        )
        .await
    }

    pub(crate) async fn leave_voice_media(&self, room_name: &str) {
        if room_name.trim().is_empty() {
            return;
        }
        let url = format!("{}/v1/sessions/leave", self.voice_media_base);
        let body = format!(r#"{{"room_name":{}}}"#, json_string(room_name));
        let _ = internal_http::post_bytes(
            &url,
            &[
                ("Content-Type", "application/json"),
                ("X-Internal-Secret", self.internal_secret),
            ],
            body.as_bytes(),
            Duration::from_secs(3),
        )
        .await;
    }
}
