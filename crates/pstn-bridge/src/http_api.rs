//! Loopback HTTP control plane for `pstn-bridge` (`127.0.0.1:18203`).

use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::bridge_session::{ActiveBridgeCallSnapshot, BridgeCallManager, StartBridgeCallRequest};
use crate::driver::DriverStatus;

#[derive(Clone)]
pub struct HttpApiState {
    pub manager: BridgeCallManager,
    pub internal_secret: Arc<String>,
}

#[derive(Debug, Serialize)]
pub struct BridgeStatusResponse {
    pub status: &'static str,
    pub service: &'static str,
    pub driver: DriverStatus,
    pub active_call: Option<ActiveBridgeCallSnapshot>,
}

#[derive(Debug, Deserialize)]
pub struct PairRequest {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_pair_duration")]
    pub duration_secs: u32,
}

fn default_true() -> bool {
    true
}

fn default_pair_duration() -> u32 {
    60
}

#[derive(Debug, Deserialize)]
pub struct TakeoverRequest {
    pub active: bool,
    /// When `true` (default, same-phone HFP mode), releases Bluetooth SCO back to the Android
    /// handset during takeover. When `false` (remote/spare-phone mode), keeps Bluetooth SCO
    /// continuously attached so the remote LiveKit `user-*` microphone streams straight into
    /// the call without any Bluetooth reconnection.
    #[serde(default = "default_true")]
    pub release_sco: bool,
}

#[derive(Debug, Deserialize)]
pub struct DtmfRequest {
    pub digits: String,
}

#[derive(Debug, Deserialize)]
pub struct WhisperRequest {
    pub text: String,
    #[serde(default)]
    pub speak_now: bool,
}

#[derive(Debug, Deserialize)]
pub struct HangupRequest {
    #[serde(default)]
    pub reason: Option<String>,
}

pub fn build_router(state: HttpApiState) -> Router {
    Router::new()
        .route("/health", get(handle_health))
        .route("/healthz", get(handle_health))
        .route("/v1/status", get(handle_status))
        .route("/v1/bluetooth/pair", post(handle_pair))
        .route("/v1/calls/start", post(handle_start_call))
        .route("/v1/calls/takeover", post(handle_takeover))
        .route("/v1/calls/dtmf", post(handle_dtmf))
        .route("/v1/calls/whisper", post(handle_whisper))
        .route("/v1/calls/hangup", post(handle_hangup))
        .with_state(state)
}

fn verify_secret(headers: &HeaderMap, expected: &str) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    if expected.is_empty() {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({ "code": "SECRET_UNSET", "message": "internal secret unset" })),
        ));
    }
    let provided = headers
        .get("x-internal-secret")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .trim();
    if !constant_time_eq(provided.as_bytes(), expected.as_bytes()) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "code": "FORBIDDEN", "message": "invalid internal secret" })),
        ));
    }
    Ok(())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

async fn handle_health(State(st): State<HttpApiState>) -> impl IntoResponse {
    let drv = st.manager.driver().status().await;
    Json(serde_json::json!({
        "status": "ok",
        "service": "pstn-bridge",
        "driver": drv.driver,
        "ready": drv.ready,
    }))
}

async fn handle_status(
    State(st): State<HttpApiState>,
    headers: HeaderMap,
) -> Result<Json<BridgeStatusResponse>, (StatusCode, Json<serde_json::Value>)> {
    verify_secret(&headers, &st.internal_secret)?;
    let driver = st.manager.driver().status().await;
    let active_call = st.manager.active_snapshot();
    Ok(Json(BridgeStatusResponse {
        status: "ok",
        service: "pstn-bridge",
        driver,
        active_call,
    }))
}

async fn handle_pair(
    State(st): State<HttpApiState>,
    headers: HeaderMap,
    Json(req): Json<PairRequest>,
) -> Result<Json<DriverStatus>, (StatusCode, Json<serde_json::Value>)> {
    verify_secret(&headers, &st.internal_secret)?;
    st.manager
        .driver()
        .set_pairable(req.enabled, req.duration_secs)
        .await
        .map(Json)
        .map_err(|msg| {
            (
                StatusCode::BAD_GATEWAY,
                Json(serde_json::json!({ "code": "BT_PAIR_ERROR", "message": msg })),
            )
        })
}

async fn handle_start_call(
    State(st): State<HttpApiState>,
    headers: HeaderMap,
    Json(req): Json<StartBridgeCallRequest>,
) -> Result<Json<ActiveBridgeCallSnapshot>, (StatusCode, Json<serde_json::Value>)> {
    verify_secret(&headers, &st.internal_secret)?;
    st.manager.start_call(req).await.map(Json).map_err(|msg| {
        (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "code": "DIAL_FAILED", "message": msg })),
        )
    })
}

async fn handle_takeover(
    State(st): State<HttpApiState>,
    headers: HeaderMap,
    Json(req): Json<TakeoverRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    verify_secret(&headers, &st.internal_secret)?;
    st.manager
        .set_takeover(req.active, req.release_sco)
        .await
        .map(|_| {
            Json(serde_json::json!({
                "ok": true,
                "human_takeover": req.active,
                "release_sco": req.release_sco
            }))
        })
        .map_err(|msg| {
            (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "code": "TAKEOVER_FAILED", "message": msg })),
            )
        })
}

async fn handle_dtmf(
    State(st): State<HttpApiState>,
    headers: HeaderMap,
    Json(req): Json<DtmfRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    verify_secret(&headers, &st.internal_secret)?;
    st.manager
        .send_dtmf_digits(&req.digits)
        .await
        .map(|_| Json(serde_json::json!({ "ok": true })))
        .map_err(|msg| {
            (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "code": "DTMF_FAILED", "message": msg })),
            )
        })
}

async fn handle_whisper(
    State(st): State<HttpApiState>,
    headers: HeaderMap,
    Json(req): Json<WhisperRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    verify_secret(&headers, &st.internal_secret)?;
    st.manager
        .send_whisper(&req.text, req.speak_now)
        .await
        .map(|_| Json(serde_json::json!({ "ok": true })))
        .map_err(|msg| {
            (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "code": "WHISPER_FAILED", "message": msg })),
            )
        })
}

async fn handle_hangup(
    State(st): State<HttpApiState>,
    headers: HeaderMap,
    Json(req): Json<HangupRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    verify_secret(&headers, &st.internal_secret)?;
    let reason = req.reason.as_deref().unwrap_or("user_hangup");
    st.manager
        .hangup(reason)
        .await
        .map(|_| Json(serde_json::json!({ "ok": true })))
        .map_err(|msg| {
            (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "code": "HANGUP_FAILED", "message": msg })),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::mock::MockPstnDriver;

    #[tokio::test]
    async fn health_is_public_and_status_enforces_internal_secret() {
        let drv = Arc::new(MockPstnDriver::new());
        let mgr = BridgeCallManager::new(drv, String::new(), "secret-123".to_string());
        let app = build_router(HttpApiState {
            manager: mgr,
            internal_secret: Arc::new("secret-123".to_string()),
        });

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::new();
        let r1 = client
            .get(format!("http://{}/healthz", addr))
            .send()
            .await
            .unwrap();
        assert_eq!(r1.status(), StatusCode::OK);

        let r2 = client
            .get(format!("http://{}/v1/status", addr))
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status(), StatusCode::FORBIDDEN);

        let r3 = client
            .get(format!("http://{}/v1/status", addr))
            .header("x-internal-secret", "secret-123")
            .send()
            .await
            .unwrap();
        assert_eq!(r3.status(), StatusCode::OK);
        server.abort();
    }
}
