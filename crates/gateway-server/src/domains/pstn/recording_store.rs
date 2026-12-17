//! PostgreSQL queries for PSTN call recording metadata and timestamped replay timelines.

use crate::pg::{PgClient, PgRow};

use super::store::{ensure_pstn_schema, uuid_param, PersistedCallItem};

#[derive(Debug, Clone)]
pub struct PersistedCallEvent {
    pub seq: i64,
    pub event_type: String,
    pub speaker: String,
    pub content: String,
    pub offset_ms: i64,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct CallRecordingLocation {
    pub call_id: String,
    pub user_id: i64,
    pub status: String,
    pub object_key: String,
    pub mime: String,
    pub duration_ms: i64,
    pub size_bytes: i64,
}

pub(super) fn row_to_persisted_call_item(r: &PgRow) -> PersistedCallItem {
    PersistedCallItem {
        id: r.get_str("id"),
        proposal_id: r.get_str("proposal_id"),
        call_id: r.get("call_id").map(ToString::to_string),
        thread_id: r.get("thread_id").map(ToString::to_string),
        phone_number: r.get_str("phone_number"),
        contact_name: r.get_str("contact_name"),
        objective: r.get_str("objective"),
        opening_line: r.get_str("opening_line"),
        opening_line_source: r.get_str("opening_line_source"),
        driver_kind: r.get_str("driver_kind"),
        status: r.get_str("status"),
        end_reason: r.get_str("end_reason"),
        summary: r.get_str("summary"),
        dtmf_history: r.get_str("dtmf_history"),
        human_takeover_used: r.get_bool("human_takeover_used"),
        turn_count: r.get_i64("turn_count").unwrap_or(0),
        duration_ms: r.get_i64("duration_ms").unwrap_or(0),
        recording_status: {
            let s = r.get_str("recording_status");
            if s.is_empty() {
                "none".to_string()
            } else {
                s
            }
        },
        recording_duration_ms: r.get_i64("recording_duration_ms").unwrap_or(0),
        recording_size_bytes: r.get_i64("recording_size_bytes").unwrap_or(0),
        created_at: r.get_str("created_at"),
        ended_at: r.get("ended_at").map(ToString::to_string),
    }
}

pub async fn mark_call_answered(pg: &PgClient, call_id: &str) -> Result<(), String> {
    ensure_pstn_schema(pg).await?;
    pg.execute_params(
        "UPDATE conversation.pstn_calls \
         SET answered_at = COALESCE(answered_at, now()), \
             status = CASE WHEN status IN ('dialing', 'ringing') THEN 'active' ELSE status END \
         WHERE call_id = $1 AND ended_at IS NULL",
        &[&call_id],
    )
    .await?;
    Ok(())
}

pub async fn mark_call_recording_processing(
    pg: &PgClient,
    call_id: &str,
    duration_ms: u64,
) -> Result<(), String> {
    ensure_pstn_schema(pg).await?;
    let dur_i64 = i64::try_from(duration_ms).unwrap_or(i64::MAX);
    pg.execute_params(
        "UPDATE conversation.pstn_calls \
         SET recording_status = CASE WHEN recording_status = 'ready' THEN 'ready' ELSE 'processing' END, \
             recording_duration_ms = GREATEST(recording_duration_ms, $1) \
         WHERE call_id = $2",
        &[&dur_i64, &call_id],
    )
    .await?;
    Ok(())
}

pub async fn mark_call_recording_ready(
    pg: &PgClient,
    call_id: &str,
    object_key: &str,
    mime: &str,
    duration_ms: u64,
    size_bytes: u64,
) -> Result<(), String> {
    ensure_pstn_schema(pg).await?;
    let dur_i64 = i64::try_from(duration_ms).unwrap_or(i64::MAX);
    let size_i64 = i64::try_from(size_bytes).unwrap_or(i64::MAX);
    pg.execute_params(
        "UPDATE conversation.pstn_calls \
         SET recording_status = 'ready', \
             recording_object_key = $1, \
             recording_mime = $2, \
             recording_duration_ms = GREATEST(recording_duration_ms, $3), \
             recording_size_bytes = $4 \
         WHERE call_id = $5",
        &[&object_key, &mime, &dur_i64, &size_i64, &call_id],
    )
    .await?;
    Ok(())
}

pub async fn mark_call_recording_failed(pg: &PgClient, call_id: &str) -> Result<(), String> {
    ensure_pstn_schema(pg).await?;
    pg.execute_params(
        "UPDATE conversation.pstn_calls \
         SET recording_status = CASE WHEN recording_status = 'ready' THEN 'ready' ELSE 'failed' END \
         WHERE call_id = $1",
        &[&call_id],
    )
    .await?;
    Ok(())
}

pub async fn find_active_call_id_by_thread(
    pg: &PgClient,
    thread_id: &str,
) -> Result<Option<String>, String> {
    ensure_pstn_schema(pg).await?;
    let tid = uuid_param(Some(thread_id));
    if tid.is_empty() {
        return Ok(None);
    }
    let rows = pg
        .query_params(
            "SELECT call_id FROM conversation.pstn_calls \
             WHERE thread_id = $1::uuid AND call_id IS NOT NULL AND ended_at IS NULL \
             ORDER BY created_at DESC LIMIT 1",
            &[&tid],
        )
        .await?;
    Ok(rows
        .first()
        .and_then(|r| r.get("call_id").map(ToString::to_string)))
}

pub async fn get_call_detail_for_user(
    pg: &PgClient,
    user_id: i64,
    is_admin: bool,
    call_id: &str,
) -> Result<Option<PersistedCallItem>, String> {
    ensure_pstn_schema(pg).await?;
    let rows = if is_admin {
        pg.query_params(
            "SELECT id::text AS id, proposal_id, call_id, thread_id::text AS thread_id, \
             phone_number, contact_name, objective, opening_line, opening_line_source, \
             driver_kind, status, end_reason, summary, dtmf_history, \
             human_takeover_used, turn_count, duration_ms, \
             recording_status, recording_duration_ms, recording_size_bytes, \
             created_at, ended_at \
             FROM conversation.pstn_calls \
             WHERE call_id = $1 LIMIT 1",
            &[&call_id],
        )
        .await?
    } else {
        pg.query_params(
            "SELECT id::text AS id, proposal_id, call_id, thread_id::text AS thread_id, \
             phone_number, contact_name, objective, opening_line, opening_line_source, \
             driver_kind, status, end_reason, summary, dtmf_history, \
             human_takeover_used, turn_count, duration_ms, \
             recording_status, recording_duration_ms, recording_size_bytes, \
             created_at, ended_at \
             FROM conversation.pstn_calls \
             WHERE call_id = $1 AND user_id = $2 LIMIT 1",
            &[&call_id, &user_id],
        )
        .await?
    };
    Ok(rows.first().map(row_to_persisted_call_item))
}

pub async fn get_latest_call_by_thread_for_user(
    pg: &PgClient,
    user_id: i64,
    is_admin: bool,
    thread_id: &str,
) -> Result<Option<PersistedCallItem>, String> {
    ensure_pstn_schema(pg).await?;
    let tid = uuid_param(Some(thread_id));
    if tid.is_empty() {
        return Ok(None);
    }
    let rows = if is_admin {
        pg.query_params(
            "SELECT id::text AS id, proposal_id, call_id, thread_id::text AS thread_id, \
             phone_number, contact_name, objective, opening_line, opening_line_source, \
             driver_kind, status, end_reason, summary, dtmf_history, \
             human_takeover_used, turn_count, duration_ms, \
             recording_status, recording_duration_ms, recording_size_bytes, \
             created_at, ended_at \
             FROM conversation.pstn_calls \
             WHERE thread_id = $1::uuid AND status NOT IN ('prepared', 'expired') \
             ORDER BY created_at DESC LIMIT 1",
            &[&tid],
        )
        .await?
    } else {
        pg.query_params(
            "SELECT id::text AS id, proposal_id, call_id, thread_id::text AS thread_id, \
             phone_number, contact_name, objective, opening_line, opening_line_source, \
             driver_kind, status, end_reason, summary, dtmf_history, \
             human_takeover_used, turn_count, duration_ms, \
             recording_status, recording_duration_ms, recording_size_bytes, \
             created_at, ended_at \
             FROM conversation.pstn_calls \
             WHERE thread_id = $1::uuid AND user_id = $2 AND status NOT IN ('prepared', 'expired') \
             ORDER BY created_at DESC LIMIT 1",
            &[&tid, &user_id],
        )
        .await?
    };
    Ok(rows.first().map(row_to_persisted_call_item))
}

pub async fn get_recording_location(
    pg: &PgClient,
    call_id: &str,
) -> Result<Option<CallRecordingLocation>, String> {
    ensure_pstn_schema(pg).await?;
    let rows = pg
        .query_params(
            "SELECT call_id, user_id, recording_status, recording_object_key, recording_mime, \
             recording_duration_ms, recording_size_bytes \
             FROM conversation.pstn_calls WHERE call_id = $1 LIMIT 1",
            &[&call_id],
        )
        .await?;
    let Some(r) = rows.first() else {
        return Ok(None);
    };
    Ok(Some(CallRecordingLocation {
        call_id: r.get_str("call_id"),
        user_id: r.get_i64("user_id").unwrap_or(0),
        status: r.get_str("recording_status"),
        object_key: r.get_str("recording_object_key"),
        mime: r.get_str("recording_mime"),
        duration_ms: r.get_i64("recording_duration_ms").unwrap_or(0),
        size_bytes: r.get_i64("recording_size_bytes").unwrap_or(0),
    }))
}

pub async fn list_call_events(
    pg: &PgClient,
    call_record_id: &str,
) -> Result<Vec<PersistedCallEvent>, String> {
    ensure_pstn_schema(pg).await?;
    let cid = uuid_param(Some(call_record_id));
    if cid.is_empty() {
        return Ok(Vec::new());
    }
    let rows = pg
        .query_params(
            "SELECT seq::bigint AS seq, event_type, speaker, content, \
             offset_ms::bigint AS offset_ms, created_at \
             FROM conversation.pstn_call_events \
             WHERE call_record_id = $1::uuid \
             ORDER BY seq ASC",
            &[&cid],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| PersistedCallEvent {
            seq: r.get_i64("seq").unwrap_or(0),
            event_type: r.get_str("event_type"),
            speaker: r.get_str("speaker"),
            content: r.get_str("content"),
            offset_ms: r.get_i64("offset_ms").unwrap_or(0).max(0),
            created_at: r.get_str("created_at"),
        })
        .collect())
}
