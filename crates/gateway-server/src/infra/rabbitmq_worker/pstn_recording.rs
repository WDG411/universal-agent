//! Async RabbitMQ consumer (`q.pstn.recording`) for post-call PSTN recording archival:
//! 1. Validates temporary WAV path written by `pstn-bridge`;
//! 2. Transcodes 16kHz mono WAV -> M4A (AAC 32kbps +faststart) via local `ffmpeg`
//!    (falling back to raw WAV upload if `ffmpeg` is unavailable);
//! 3. Uploads audio to MinIO (`minio_voice_bucket`, key `pstn-recordings/{user_id}/{call_id}.{ext}`);
//! 4. Updates `conversation.pstn_calls` recording metadata and removes local temp files;
//! 5. Emits a `pstn_recording_ready` SSE event on `stream:chat:{thread_id}` for live client refresh.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::domains::pstn::recording_store::{
    mark_call_recording_failed, mark_call_recording_ready,
};

use super::consumers::run_idempotent;
use super::{PstnRecordingArchivePayload, WorkerDeps, QUEUE_PSTN_RECORDING};

const RECORDING_LEASE_SECS: i64 = 180;
const DEFAULT_RECORDING_TMP_DIR: &str = "/tmp/agent-react-pstn-recordings";

fn allowed_tmp_dir() -> PathBuf {
    std::env::var("PSTN_RECORDING_TMP_DIR")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_RECORDING_TMP_DIR))
}

fn validate_wav_path(raw_path: &str) -> Result<PathBuf, String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("empty local_wav_path".to_string());
    }
    let path = PathBuf::from(trimmed);
    let canon_dir = std::fs::canonicalize(allowed_tmp_dir())
        .unwrap_or_else(|_| allowed_tmp_dir());
    let canon_file = std::fs::canonicalize(&path)
        .map_err(|e| format!("recording wav not found ({trimmed}): {e}"))?;
    if !canon_file.starts_with(&canon_dir) {
        return Err(format!(
            "refusing recording path outside allowed tmp dir: {}",
            canon_file.display()
        ));
    }
    if canon_file.extension().and_then(|e| e.to_str()) != Some("wav") {
        return Err("recording file must have .wav extension".to_string());
    }
    Ok(canon_file)
}

fn transcode_wav_to_m4a_blocking(wav_path: &Path) -> Result<(Vec<u8>, &'static str, &'static str), String> {
    let m4a_path = wav_path.with_extension("m4a");
    let _ = std::fs::remove_file(&m4a_path);

    let ffmpeg_ok = Command::new("ffmpeg")
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
        ])
        .arg(wav_path)
        .args([
            "-ac",
            "1",
            "-ar",
            "16000",
            "-c:a",
            "aac",
            "-b:a",
            "32k",
            "-movflags",
            "+faststart",
        ])
        .arg(&m4a_path)
        .output();

    match ffmpeg_ok {
        Ok(out) if out.status.success() && m4a_path.is_file() => {
            let bytes = std::fs::read(&m4a_path)
                .map_err(|e| format!("read transcoded m4a failed: {e}"))?;
            let _ = std::fs::remove_file(&m4a_path);
            if !bytes.is_empty() {
                return Ok((bytes, "m4a", "audio/mp4"));
            }
        }
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            eprintln!(
                "[pstn-recording] ffmpeg transcode failed (status={}), falling back to WAV: {}",
                out.status,
                stderr.trim()
            );
            let _ = std::fs::remove_file(&m4a_path);
        }
        Err(err) => {
            eprintln!(
                "[pstn-recording] ffmpeg spawn failed ({err}), falling back to raw WAV upload"
            );
        }
    }

    let wav_bytes = std::fs::read(wav_path)
        .map_err(|e| format!("read raw wav fallback failed: {e}"))?;
    if wav_bytes.len() <= 44 {
        return Err("recording wav contains no audio samples".to_string());
    }
    Ok((wav_bytes, "wav", "audio/wav"))
}

pub(crate) async fn process_pstn_recording_job(
    deps: &WorkerDeps,
    payload: &PstnRecordingArchivePayload,
) -> Result<(), String> {
    let Some(minio) = deps.minio.as_ref() else {
        let _ = mark_call_recording_failed(&deps.pg, &payload.call_id).await;
        return Err("MinIO client unavailable for PSTN recording archival".to_string());
    };

    let wav_path = match validate_wav_path(&payload.local_wav_path) {
        Ok(p) => p,
        Err(err) => {
            // File already deleted or invalid path: mark failed cleanly and avoid infinite retry loops
            // if the temp file is genuinely gone.
            let _ = mark_call_recording_failed(&deps.pg, &payload.call_id).await;
            eprintln!(
                "[pstn-recording] skip call={} invalid wav path: {}",
                payload.call_id, err
            );
            return Ok(());
        }
    };

    let wav_for_block = wav_path.clone();
    let (audio_bytes, ext, mime) = tokio::task::spawn_blocking(move || {
        transcode_wav_to_m4a_blocking(&wav_for_block)
    })
    .await
    .map_err(|e| format!("transcode task join error: {e}"))??;

    let bucket = deps.config.minio_voice_bucket.trim();
    let safe_call_id: String = payload
        .call_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(80)
        .collect();
    let safe_user_id: String = payload
        .user_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(40)
        .collect();
    let object_key = format!("pstn-recordings/{safe_user_id}/{safe_call_id}.{ext}");
    let size_bytes = audio_bytes.len() as u64;

    minio.ensure_bucket(bucket).await?;
    minio
        .put_object(bucket, &object_key, mime, &audio_bytes)
        .await?;

    mark_call_recording_ready(
        &deps.pg,
        &payload.call_id,
        &object_key,
        mime,
        payload.duration_ms,
        size_bytes,
    )
    .await?;

    let _ = std::fs::remove_file(&wav_path);

    if let Some(pool) = deps.redis_pool.as_ref() {
        let tid = payload.thread_id.trim();
        if !tid.is_empty() {
            let stream_key = format!("stream:chat:{tid}");
            let data = serde_json::json!({
                "call_id": payload.call_id,
                "thread_id": tid,
                "recording_status": "ready",
                "recording_duration_ms": payload.duration_ms,
                "recording_size_bytes": size_bytes,
            })
            .to_string();
            let _ = pool
                .xadd_raw(
                    &stream_key,
                    &[
                        ("event", "pstn_recording_ready"),
                        ("data", data.as_str()),
                    ],
                    Some(1000),
                )
                .await;
        }
    }

    eprintln!(
        "[pstn-recording] archived call={} -> {}/{} ({} bytes, {}ms, {})",
        payload.call_id, bucket, object_key, size_bytes, payload.duration_ms, mime
    );
    Ok(())
}

pub(super) async fn handle_pstn_recording(
    deps: WorkerDeps,
    body: Vec<u8>,
) -> Result<(), String> {
    let payload: PstnRecordingArchivePayload = serde_json::from_slice(&body)
        .map_err(|e| format!("malformed payload: PstnRecordingArchivePayload: {e}"))?;
    run_idempotent(
        &deps.outbox,
        QUEUE_PSTN_RECORDING,
        &payload.event_key,
        RECORDING_LEASE_SECS,
        || async { process_pstn_recording_job(&deps, &payload).await },
    )
    .await
}
