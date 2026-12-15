//! PostgreSQL repository for `identity.voice_profiles` and standard LiveKit HS256 JWT minting.
//!
//! Pure standard library (zero external crates, rustc 1.63.0 compatible).
//! Strictly adheres to the Zero Fake Voices invariant: voice profiles are read directly
//! from `identity.voice_profiles` with no hardcoded placeholder voices, and LiveKit room
//! access tokens are real RFC 7519 HS256 JWTs signed with HMAC-SHA256.

use crate::crypto::{
    base64url_decode, base64url_encode, constant_time_eq, hmac_sha256, unix_now_secs,
};
use crate::json::{json_string, parse_json, JsonValue};
use crate::pg::{PgClient, PgRow};

pub const ALLOWED_VOICE_STATUSES: &[&str] = &["pending", "ready", "failed"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceProfileRecord {
    pub id: String,
    pub user_id: i64,
    pub model_id: String,
    pub name: String,
    pub upstream_voice_id: String,
    pub ref_audio_uri: Option<String>,
    pub speaker_embedding_uri: Option<String>,
    pub status: String,
    pub created_at: u64,
    pub updated_at: u64,
}

fn validate_nonblank(field: &str, value: &str, max_len: usize) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(format!("{} cannot be empty", field));
    }
    if trimmed.chars().count() > max_len {
        return Err(format!("{} exceeds maximum length of {}", field, max_len));
    }
    Ok(trimmed.to_string())
}

fn row_to_voice_profile(row: &PgRow) -> VoiceProfileRecord {
    VoiceProfileRecord {
        id: row.get_str("id"),
        user_id: row.get_i64("user_id").unwrap_or(0),
        model_id: row.get_str("model_id"),
        name: row.get_str("name"),
        upstream_voice_id: row.get_str("upstream_voice_id"),
        ref_audio_uri: row
            .get("ref_audio_uri")
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string()),
        speaker_embedding_uri: row
            .get("speaker_embedding_uri")
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string()),
        status: row.get_str("status"),
        created_at: row.get_u64("created_epoch").unwrap_or(0),
        updated_at: row.get_u64("updated_epoch").unwrap_or(0),
    }
}

// ============================================================================
// identity.voice_profiles CRUD (Zero Fake Voices)
// ============================================================================

const CREATE_VOICE_PROFILE_SQL: &str =
    "INSERT INTO identity.voice_profiles \
     (user_id, model_id, name, upstream_voice_id, ref_audio_uri, speaker_embedding_uri, status) \
     VALUES ($1, $2, $3, $4, $5, $6, $7) \
     RETURNING id::text AS id, user_id, model_id, name, upstream_voice_id, \
     ref_audio_uri, speaker_embedding_uri, status, \
     EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
     EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch";

/// List all voice profiles owned by `user_id` directly from `identity.voice_profiles`.
/// Never synthesizes or injects hardcoded placeholder voices.
pub async fn list_voice_profiles(pg: &PgClient, user_id: i64) -> Result<Vec<VoiceProfileRecord>, String> {
    let sql =
        "SELECT id::text AS id, user_id, model_id, name, upstream_voice_id, \
         ref_audio_uri, speaker_embedding_uri, status, \
         EXTRACT(EPOCH FROM created_at)::bigint AS created_epoch, \
         EXTRACT(EPOCH FROM updated_at)::bigint AS updated_epoch \
         FROM identity.voice_profiles \
         WHERE user_id = $1 \
         ORDER BY created_at DESC";
    let rows = pg.query_params(sql, &[&user_id]).await?;
    Ok(rows.iter().map(row_to_voice_profile).collect())
}

pub(crate) fn validate_create_voice_profile_inputs(
    model_id: &str,
    name: &str,
    upstream_voice_id: &str,
    ref_audio_uri: Option<&str>,
    speaker_embedding_uri: Option<&str>,
    status: &str,
) -> Result<(String, String, String, Option<String>, Option<String>, String), String> {
    let model_clean = validate_nonblank("model_id", model_id, 255)?;
    let name_clean = validate_nonblank("name", name, 80)?;
    let upstream_clean = validate_nonblank("upstream_voice_id", upstream_voice_id, 255)?;
    let status_clean = status.trim();
    if !ALLOWED_VOICE_STATUSES.contains(&status_clean) {
        return Err(format!(
            "invalid voice profile status '{}': must be pending, ready, or failed",
            status_clean
        ));
    }
    let ref_clean = ref_audio_uri
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let emb_clean = speaker_embedding_uri
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok((
        model_clean,
        name_clean,
        upstream_clean,
        ref_clean,
        emb_clean,
        status_clean.to_string(),
    ))
}

/// Create a new cloned voice profile row in `identity.voice_profiles`.
pub async fn create_voice_profile(
    pg: &PgClient,
    user_id: i64,
    model_id: &str,
    name: &str,
    upstream_voice_id: &str,
    ref_audio_uri: Option<&str>,
    speaker_embedding_uri: Option<&str>,
    status: &str,
) -> Result<VoiceProfileRecord, String> {
    let (model_clean, name_clean, upstream_clean, ref_clean, emb_clean, status_clean) =
        validate_create_voice_profile_inputs(
            model_id,
            name,
            upstream_voice_id,
            ref_audio_uri,
            speaker_embedding_uri,
            status,
        )?;
    let rows = pg
        .query_params(
            CREATE_VOICE_PROFILE_SQL,
            &[
                &user_id,
                &model_clean,
                &name_clean,
                &upstream_clean,
                &ref_clean,
                &emb_clean,
                &status_clean,
            ],
        )
        .await?;
    rows.first()
        .map(row_to_voice_profile)
        .ok_or_else(|| "create_voice_profile returned no row".to_string())
}

/// Delete a user-owned voice profile from `identity.voice_profiles`.
/// Returns `true` if a row was deleted.
pub async fn delete_voice_profile(
    pg: &PgClient,
    user_id: i64,
    voice_id: &str,
) -> Result<bool, String> {
    let voice_id_clean = validate_nonblank("voice_id", voice_id, 64)?;
    let sql = "DELETE FROM identity.voice_profiles \
               WHERE id::text = $1 AND user_id = $2 \
               RETURNING id::text AS id";
    let rows = pg.query_params(sql, &[&voice_id_clean, &user_id]).await?;
    Ok(!rows.is_empty())
}

// ============================================================================
// Standard LiveKit HS256 Access Token (JWT)
// ============================================================================

/// Mint a standard LiveKit HS256 JWT access token using `unix_now_secs()` as `nbf`.
pub fn mint_livekit_jwt(
    api_key: &str,
    api_secret: &str,
    room_name: &str,
    identity: &str,
    ttl_secs: u64,
) -> Result<String, String> {
    mint_livekit_jwt_at(
        api_key,
        api_secret,
        room_name,
        identity,
        ttl_secs,
        unix_now_secs(),
    )
}

/// Deterministic variant of [`mint_livekit_jwt`] with explicit `now_unix` for testing.
pub fn mint_livekit_jwt_at(
    api_key: &str,
    api_secret: &str,
    room_name: &str,
    identity: &str,
    ttl_secs: u64,
    now_unix: u64,
) -> Result<String, String> {
    let api_key = api_key.trim();
    let api_secret = api_secret.trim();
    let room_name = room_name.trim();
    let identity = identity.trim();

    if api_key.is_empty() {
        return Err("livekit api_key cannot be empty".to_string());
    }
    if api_secret.is_empty() {
        return Err("livekit api_secret cannot be empty".to_string());
    }
    if room_name.is_empty() {
        return Err("livekit room_name cannot be empty".to_string());
    }
    if identity.is_empty() {
        return Err("livekit identity cannot be empty".to_string());
    }
    if ttl_secs == 0 {
        return Err("livekit ttl_secs must be greater than 0".to_string());
    }

    let nbf = now_unix;
    let exp = now_unix
        .checked_add(ttl_secs)
        .ok_or_else(|| "livekit token expiration overflow".to_string())?;

    let header_json = r#"{"alg":"HS256","typ":"JWT"}"#;
    let payload_json = format!(
        r#"{{"iss":{},"sub":{},"nbf":{},"exp":{},"video":{{"roomJoin":true,"room":{},"canPublish":true,"canSubscribe":true,"canPublishData":true}}}}"#,
        json_string(api_key),
        json_string(identity),
        nbf,
        exp,
        json_string(room_name),
    );

    let header_b64 = base64url_encode(header_json.as_bytes());
    let payload_b64 = base64url_encode(payload_json.as_bytes());
    let signing_input = format!("{}.{}", header_b64, payload_b64);
    let sig = hmac_sha256(api_secret.as_bytes(), signing_input.as_bytes());
    let sig_b64 = base64url_encode(&sig);

    Ok(format!("{}.{}", signing_input, sig_b64))
}

/// Verify a LiveKit HS256 JWT signature and expiration against `api_secret` and `now_unix`,
/// returning the parsed JSON payload on success.
pub fn verify_livekit_jwt(
    token: &str,
    api_secret: &str,
    now_unix: u64,
) -> Result<JsonValue, String> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        return Err("invalid JWT structure: expected 3 segments".to_string());
    }
    let header_bytes = base64url_decode(parts[0]).map_err(|e| e.to_string())?;
    let header_str = std::str::from_utf8(&header_bytes).map_err(|_| "invalid header utf-8")?;
    let header_json = parse_json(header_str).map_err(|e| e.to_string())?;
    if header_json.get_str("alg") != Some("HS256") {
        return Err("unsupported JWT alg (expected HS256)".to_string());
    }

    let signing_input = format!("{}.{}", parts[0], parts[1]);
    let expected_sig = hmac_sha256(api_secret.as_bytes(), signing_input.as_bytes());
    let actual_sig = base64url_decode(parts[2]).map_err(|e| e.to_string())?;
    if !constant_time_eq(&expected_sig, &actual_sig) {
        return Err("invalid LiveKit JWT signature".to_string());
    }

    let payload_bytes = base64url_decode(parts[1]).map_err(|e| e.to_string())?;
    let payload_str = std::str::from_utf8(&payload_bytes).map_err(|_| "invalid payload utf-8")?;
    let payload = parse_json(payload_str).map_err(|e| e.to_string())?;
    let exp = payload
        .get_u64("exp")
        .ok_or_else(|| "missing exp claim".to_string())?;
    if now_unix >= exp {
        return Err("LiveKit JWT expired".to_string());
    }
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mints_and_verifies_standard_livekit_hs256_jwt() {
        let now = 1_765_000_000u64;
        let token = mint_livekit_jwt_at(
            "APIKeyLiveKit123",
            "super_secret_livekit_key_2026",
            "voice-room-42",
            "user-99",
            600,
            now,
        )
        .expect("mint token");

        // Must have exact 3-segment JWT structure without base64 padding
        let parts: Vec<&str> = token.split('.').collect();
        assert_eq!(parts.len(), 3);
        assert!(!token.contains('='));

        // Verify signature & header
        let payload =
            verify_livekit_jwt(&token, "super_secret_livekit_key_2026", now + 10).expect("verify");
        assert_eq!(payload.get_str("iss"), Some("APIKeyLiveKit123"));
        assert_eq!(payload.get_str("sub"), Some("user-99"));
        assert_eq!(payload.get_u64("nbf"), Some(now));
        assert_eq!(payload.get_u64("exp"), Some(now + 600));

        let video = payload.get("video").expect("video grant object");
        assert_eq!(video.get_bool("roomJoin"), Some(true));
        assert_eq!(video.get_str("room"), Some("voice-room-42"));
        assert_eq!(video.get_bool("canPublish"), Some(true));
        assert_eq!(video.get_bool("canSubscribe"), Some(true));
        assert_eq!(video.get_bool("canPublishData"), Some(true));

        // Wrong secret or expired timestamp must fail
        assert!(verify_livekit_jwt(&token, "wrong_secret", now + 10).is_err());
        assert!(verify_livekit_jwt(&token, "super_secret_livekit_key_2026", now + 600).is_err());
    }

    #[test]
    fn rejects_invalid_livekit_jwt_inputs() {
        assert!(mint_livekit_jwt("", "sec", "room", "id", 60).is_err());
        assert!(mint_livekit_jwt("key", "", "room", "id", 60).is_err());
        assert!(mint_livekit_jwt("key", "sec", "", "id", 60).is_err());
        assert!(mint_livekit_jwt("key", "sec", "room", "", 60).is_err());
        assert!(mint_livekit_jwt("key", "sec", "room", "id", 0).is_err());
    }

    #[test]
    fn validates_voice_profile_sql_and_status_constraint() {
        let (model, name, upstream, ref_uri, emb_uri, status) =
            validate_create_voice_profile_inputs(
                "cosyvoice2-0.5b",
                "My Cloned Voice",
                "spk_user12_01",
                Some("minio://voice-prompts/refs/12/v1.wav"),
                Some("minio://voice-prompts/embeddings/12/v1.prompt.bin"),
                "ready",
            )
            .expect("valid voice profile inputs");
        assert!(CREATE_VOICE_PROFILE_SQL.contains("INSERT INTO identity.voice_profiles"));
        assert!(CREATE_VOICE_PROFILE_SQL.contains("VALUES ($1, $2, $3, $4, $5, $6, $7)"));
        assert_eq!(model, "cosyvoice2-0.5b");
        assert_eq!(name, "My Cloned Voice");
        assert_eq!(upstream, "spk_user12_01");
        assert_eq!(
            ref_uri.as_deref(),
            Some("minio://voice-prompts/refs/12/v1.wav")
        );
        assert_eq!(
            emb_uri.as_deref(),
            Some("minio://voice-prompts/embeddings/12/v1.prompt.bin")
        );
        assert_eq!(status, "ready");

        assert!(validate_create_voice_profile_inputs(
            "cosyvoice2-0.5b",
            "Bad Status",
            "spk_1",
            None,
            None,
            "invalid_status",
        )
        .is_err());
    }
}
