//! PostgreSQL persistence for the PSTN outbound calling domain:
//! - `identity.user_pstn_personas`
//! - `identity.pstn_contacts`
//! - `identity.pstn_call_templates`
//! - `conversation.pstn_calls`
//! - `conversation.pstn_call_events`
//!
//! All tables follow the workspace zero-physical-FK baseline and are bootstrapped idempotently
//! on first access so existing production databases require zero manual migration steps.

use std::time::Instant;

use tokio::sync::OnceCell;

use crate::pg::{PgClient, PgRow};

use super::policy::{ActivePstnCallRecord, PstnCallProposal};

static PSTN_SCHEMA_READY: OnceCell<()> = OnceCell::const_new();

const PSTN_DDL_STATEMENTS: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS identity.user_pstn_personas (\
     id uuid PRIMARY KEY DEFAULT gen_random_uuid(), \
     user_id bigint NOT NULL, \
     name varchar(64) NOT NULL DEFAULT '默认分身' CONSTRAINT ck_user_pstn_personas_name_nonblank CHECK (length(btrim(name)) > 0), \
     self_name varchar(64) NOT NULL DEFAULT '', \
     speaking_style varchar(120) NOT NULL DEFAULT '', \
     background text NOT NULL DEFAULT '', \
     default_voice_id varchar(120) NOT NULL DEFAULT '', \
     default_speed numeric(4,2) NOT NULL DEFAULT 1.00 CONSTRAINT ck_user_pstn_personas_speed CHECK (default_speed >= 0.50 AND default_speed <= 2.00), \
     is_default boolean NOT NULL DEFAULT false, \
     created_at timestamptz NOT NULL DEFAULT now(), \
     updated_at timestamptz NOT NULL DEFAULT now())",
    "CREATE INDEX IF NOT EXISTS ix_user_pstn_personas_user ON identity.user_pstn_personas (user_id, is_default DESC, updated_at DESC)",
    "CREATE UNIQUE INDEX IF NOT EXISTS ux_user_pstn_personas_default ON identity.user_pstn_personas (user_id) WHERE is_default = true",
    "DROP TRIGGER IF EXISTS trg_user_pstn_personas_touch_updated_at ON identity.user_pstn_personas",
    "CREATE TRIGGER trg_user_pstn_personas_touch_updated_at BEFORE UPDATE ON identity.user_pstn_personas FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at()",
    "CREATE TABLE IF NOT EXISTS identity.pstn_contacts (\
     id uuid PRIMARY KEY DEFAULT gen_random_uuid(), \
     user_id bigint NOT NULL, \
     display_name varchar(80) NOT NULL CONSTRAINT ck_pstn_contacts_name_nonblank CHECK (length(btrim(display_name)) > 0), \
     phone_number varchar(32) NOT NULL CONSTRAINT ck_pstn_contacts_phone_nonblank CHECK (length(btrim(phone_number)) > 0), \
     relationship varchar(40) NOT NULL DEFAULT '', \
     preferred_persona_id uuid, \
     notes text NOT NULL DEFAULT '', \
     call_count integer NOT NULL DEFAULT 0 CHECK (call_count >= 0), \
     last_called_at timestamptz, \
     created_at timestamptz NOT NULL DEFAULT now(), \
     updated_at timestamptz NOT NULL DEFAULT now())",
    "CREATE UNIQUE INDEX IF NOT EXISTS ux_pstn_contacts_user_phone ON identity.pstn_contacts (user_id, phone_number)",
    "CREATE INDEX IF NOT EXISTS ix_pstn_contacts_user_recent ON identity.pstn_contacts (user_id, last_called_at DESC NULLS LAST, updated_at DESC)",
    "DROP TRIGGER IF EXISTS trg_pstn_contacts_touch_updated_at ON identity.pstn_contacts",
    "CREATE TRIGGER trg_pstn_contacts_touch_updated_at BEFORE UPDATE ON identity.pstn_contacts FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at()",
    "CREATE TABLE IF NOT EXISTS identity.pstn_call_templates (\
     id uuid PRIMARY KEY DEFAULT gen_random_uuid(), \
     user_id bigint NOT NULL, \
     title varchar(80) NOT NULL CONSTRAINT ck_pstn_call_templates_title_nonblank CHECK (length(btrim(title)) > 0), \
     objective_template text NOT NULL CONSTRAINT ck_pstn_call_templates_obj_nonblank CHECK (length(btrim(objective_template)) > 0), \
     opening_line_template text NOT NULL DEFAULT '', \
     extra_context text NOT NULL DEFAULT '', \
     persona_id uuid, \
     sort_order integer NOT NULL DEFAULT 0, \
     created_at timestamptz NOT NULL DEFAULT now(), \
     updated_at timestamptz NOT NULL DEFAULT now())",
    "CREATE INDEX IF NOT EXISTS ix_pstn_call_templates_user ON identity.pstn_call_templates (user_id, sort_order ASC, updated_at DESC)",
    "DROP TRIGGER IF EXISTS trg_pstn_call_templates_touch_updated_at ON identity.pstn_call_templates",
    "CREATE TRIGGER trg_pstn_call_templates_touch_updated_at BEFORE UPDATE ON identity.pstn_call_templates FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at()",
    "CREATE TABLE IF NOT EXISTS conversation.pstn_calls (\
     id uuid PRIMARY KEY DEFAULT gen_random_uuid(), \
     proposal_id varchar(80) NOT NULL UNIQUE, \
     call_id varchar(80) UNIQUE, \
     user_id bigint NOT NULL, \
     thread_id uuid, \
     persona_id uuid, \
     contact_id uuid, \
     room_name varchar(120) NOT NULL DEFAULT '', \
     driver_kind varchar(32) NOT NULL DEFAULT '', \
     phone_number varchar(32) NOT NULL, \
     contact_name varchar(80) NOT NULL DEFAULT '', \
     objective text NOT NULL, \
     extra_context text NOT NULL DEFAULT '', \
     opening_line text NOT NULL DEFAULT '', \
     opening_line_source varchar(16) NOT NULL DEFAULT 'template' CONSTRAINT ck_pstn_calls_opening_source CHECK (opening_line_source IN ('user', 'llm', 'template')), \
     voice_id varchar(120) NOT NULL DEFAULT '', \
     speech_speed numeric(4,2) NOT NULL DEFAULT 1.00 CONSTRAINT ck_pstn_calls_speed CHECK (speech_speed >= 0.50 AND speech_speed <= 2.00), \
     status varchar(24) NOT NULL DEFAULT 'prepared' CONSTRAINT ck_pstn_calls_status CHECK (status IN ('prepared', 'expired', 'cancelled', 'dialing', 'ringing', 'active', 'human_takeover', 'ended', 'failed')), \
     end_reason varchar(64) NOT NULL DEFAULT '', \
     system_prompt_snapshot text NOT NULL DEFAULT '', \
     summary text NOT NULL DEFAULT '', \
     dtmf_history varchar(64) NOT NULL DEFAULT '', \
     human_takeover_used boolean NOT NULL DEFAULT false, \
     turn_count integer NOT NULL DEFAULT 0 CHECK (turn_count >= 0), \
     duration_ms bigint NOT NULL DEFAULT 0 CHECK (duration_ms >= 0), \
     expires_at timestamptz, \
     started_at timestamptz, \
     answered_at timestamptz, \
     ended_at timestamptz, \
     created_at timestamptz NOT NULL DEFAULT now(), \
     updated_at timestamptz NOT NULL DEFAULT now())",
    "CREATE INDEX IF NOT EXISTS ix_pstn_calls_user_created ON conversation.pstn_calls (user_id, created_at DESC)",
    "CREATE INDEX IF NOT EXISTS ix_pstn_calls_user_status ON conversation.pstn_calls (user_id, status, updated_at DESC)",
    "CREATE INDEX IF NOT EXISTS ix_pstn_calls_thread ON conversation.pstn_calls (thread_id) WHERE thread_id IS NOT NULL",
    "DROP TRIGGER IF EXISTS trg_pstn_calls_touch_updated_at ON conversation.pstn_calls",
    "CREATE TRIGGER trg_pstn_calls_touch_updated_at BEFORE UPDATE ON conversation.pstn_calls FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at()",
    "CREATE TABLE IF NOT EXISTS conversation.pstn_call_events (\
     id bigserial PRIMARY KEY, \
     call_record_id uuid NOT NULL, \
     seq integer NOT NULL CHECK (seq >= 1), \
     event_type varchar(24) NOT NULL CONSTRAINT ck_pstn_call_events_type CHECK (event_type IN ('remote_asr', 'ai_utterance', 'whisper_hint', 'dtmf', 'takeover', 'state_change')), \
     speaker varchar(16) NOT NULL DEFAULT 'system' CONSTRAINT ck_pstn_call_events_speaker CHECK (speaker IN ('remote', 'ai', 'owner', 'system')), \
     content text NOT NULL DEFAULT '', \
     metadata jsonb NOT NULL DEFAULT '{}'::jsonb, \
     offset_ms integer NOT NULL DEFAULT 0 CHECK (offset_ms >= 0), \
     created_at timestamptz NOT NULL DEFAULT now())",
    "CREATE UNIQUE INDEX IF NOT EXISTS ux_pstn_call_events_call_seq ON conversation.pstn_call_events (call_record_id, seq)",
    "CREATE INDEX IF NOT EXISTS ix_pstn_call_events_call_type ON conversation.pstn_call_events (call_record_id, event_type, seq)",
    "ALTER TABLE conversation.pstn_calls ADD COLUMN IF NOT EXISTS recording_status varchar(16) NOT NULL DEFAULT 'none'",
    "ALTER TABLE conversation.pstn_calls ADD COLUMN IF NOT EXISTS recording_object_key varchar(256) NOT NULL DEFAULT ''",
    "ALTER TABLE conversation.pstn_calls ADD COLUMN IF NOT EXISTS recording_mime varchar(64) NOT NULL DEFAULT ''",
    "ALTER TABLE conversation.pstn_calls ADD COLUMN IF NOT EXISTS recording_duration_ms bigint NOT NULL DEFAULT 0",
    "ALTER TABLE conversation.pstn_calls ADD COLUMN IF NOT EXISTS recording_size_bytes bigint NOT NULL DEFAULT 0",
    "ALTER TABLE identity.pstn_contacts ADD COLUMN IF NOT EXISTS nickname varchar(64) NOT NULL DEFAULT ''",
    "ALTER TABLE identity.pstn_contacts ADD COLUMN IF NOT EXISTS profile_background text NOT NULL DEFAULT ''",
    "ALTER TABLE identity.pstn_contacts ADD COLUMN IF NOT EXISTS communication_tips text NOT NULL DEFAULT ''",
];

#[derive(Debug, Clone, Default)]
pub struct PstnPersona {
    pub id: Option<String>,
    pub name: String,
    pub self_name: String,
    pub speaking_style: String,
    pub background: String,
    pub default_voice_id: String,
    pub default_speed: f64,
    pub is_default: bool,
    pub updated_at: Option<String>,
}

impl PstnPersona {
    pub fn empty_default() -> Self {
        Self {
            id: None,
            name: "默认分身".to_string(),
            self_name: String::new(),
            speaking_style: String::new(),
            background: String::new(),
            default_voice_id: String::new(),
            default_speed: 1.0,
            is_default: true,
            updated_at: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct UpsertPersonaInput {
    pub name: String,
    pub self_name: String,
    pub speaking_style: String,
    pub background: String,
    pub default_voice_id: String,
    pub default_speed: f64,
}

#[derive(Debug, Clone)]
pub struct PersistedCallItem {
    pub id: String,
    pub proposal_id: String,
    pub call_id: Option<String>,
    pub thread_id: Option<String>,
    pub phone_number: String,
    pub contact_name: String,
    pub objective: String,
    pub opening_line: String,
    pub opening_line_source: String,
    pub driver_kind: String,
    pub status: String,
    pub end_reason: String,
    pub summary: String,
    pub dtmf_history: String,
    pub human_takeover_used: bool,
    pub turn_count: i64,
    pub duration_ms: i64,
    pub recording_status: String,
    pub recording_duration_ms: i64,
    pub recording_size_bytes: i64,
    pub created_at: String,
    pub ended_at: Option<String>,
}

pub async fn ensure_pstn_schema(pg: &PgClient) -> Result<(), String> {
    PSTN_SCHEMA_READY
        .get_or_try_init(|| async {
            for stmt in PSTN_DDL_STATEMENTS {
                pg.execute_params(stmt, &[]).await?;
            }
            Ok::<(), String>(())
        })
        .await
        .map(|_| ())
}

fn is_uuid_like(raw: &str) -> bool {
    let b = raw.as_bytes();
    if b.len() != 36 {
        return false;
    }
    for (idx, &ch) in b.iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if ch != b'-' {
                return false;
            }
        } else if !ch.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

pub(super) fn uuid_param(opt: Option<&str>) -> &str {
    opt.map(str::trim)
        .filter(|s| is_uuid_like(s))
        .unwrap_or("")
}

pub(super) fn row_to_persona(row: &PgRow) -> PstnPersona {
    PstnPersona {
        id: row.get("id").map(ToString::to_string),
        name: row.get_str("name"),
        self_name: row.get_str("self_name"),
        speaking_style: row.get_str("speaking_style"),
        background: row.get_str("background"),
        default_voice_id: row.get_str("default_voice_id"),
        default_speed: row.get_f64("default_speed").unwrap_or(1.0).clamp(0.5, 2.0),
        is_default: row.get_bool("is_default"),
        updated_at: row.get("updated_at").map(ToString::to_string),
    }
}

pub async fn get_default_persona(pg: &PgClient, user_id: i64) -> Result<PstnPersona, String> {
    ensure_pstn_schema(pg).await?;
    let rows = pg
        .query_params(
            "SELECT id::text AS id, name, self_name, speaking_style, background, \
             default_voice_id, default_speed::float8 AS default_speed, is_default, updated_at \
             FROM identity.user_pstn_personas \
             WHERE user_id = $1 \
             ORDER BY is_default DESC, updated_at DESC \
             LIMIT 1",
            &[&user_id],
        )
        .await?;
    Ok(rows
        .first()
        .map(row_to_persona)
        .unwrap_or_else(PstnPersona::empty_default))
}

pub async fn upsert_default_persona(
    pg: &PgClient,
    user_id: i64,
    input: &UpsertPersonaInput,
) -> Result<PstnPersona, String> {
    ensure_pstn_schema(pg).await?;
    let name = if input.name.trim().is_empty() {
        "默认分身".to_string()
    } else {
        input.name.trim().chars().take(64).collect()
    };
    let self_name: String = input.self_name.trim().chars().take(64).collect();
    let speaking_style: String = input.speaking_style.trim().chars().take(120).collect();
    let background: String = input.background.trim().chars().take(2000).collect();
    let default_voice_id: String = input.default_voice_id.trim().chars().take(120).collect();
    let default_speed = input.default_speed.clamp(0.5, 2.0);

    let existing = pg
        .query_params(
            "SELECT id::text AS id FROM identity.user_pstn_personas \
             WHERE user_id = $1 AND is_default = true LIMIT 1",
            &[&user_id],
        )
        .await?;

    let rows = if let Some(id_str) = existing.first().and_then(|r| r.get("id")) {
        pg.query_params(
            "UPDATE identity.user_pstn_personas \
             SET name = $1, self_name = $2, speaking_style = $3, background = $4, \
                 default_voice_id = $5, default_speed = ($6::float8)::numeric(4,2) \
             WHERE id = $7::uuid \
             RETURNING id::text AS id, name, self_name, speaking_style, background, \
                       default_voice_id, default_speed::float8 AS default_speed, is_default, updated_at",
            &[
                &name,
                &self_name,
                &speaking_style,
                &background,
                &default_voice_id,
                &default_speed,
                &id_str,
            ],
        )
        .await?
    } else {
        pg.query_params(
            "INSERT INTO identity.user_pstn_personas \
             (user_id, name, self_name, speaking_style, background, default_voice_id, default_speed, is_default) \
             VALUES ($1, $2, $3, $4, $5, $6, ($7::float8)::numeric(4,2), true) \
             RETURNING id::text AS id, name, self_name, speaking_style, background, \
                       default_voice_id, default_speed::float8 AS default_speed, is_default, updated_at",
            &[
                &user_id,
                &name,
                &self_name,
                &speaking_style,
                &background,
                &default_voice_id,
                &default_speed,
            ],
        )
        .await?
    };

    rows.first()
        .map(row_to_persona)
        .ok_or_else(|| "upsert_default_persona returned no row".to_string())
}

pub async fn insert_prepared_call(
    pg: &PgClient,
    user_id: i64,
    prop: &PstnCallProposal,
) -> Result<(), String> {
    ensure_pstn_schema(pg).await?;
    let tid = uuid_param(prop.thread_id.as_deref());
    let pid = uuid_param(prop.persona_id.as_deref());
    let speed = prop.speed.clamp(0.5, 2.0);
    pg.execute_params(
        "INSERT INTO conversation.pstn_calls \
         (proposal_id, user_id, thread_id, persona_id, phone_number, contact_name, \
          objective, extra_context, opening_line, opening_line_source, voice_id, \
          speech_speed, status, expires_at) \
         VALUES ($1, $2, NULLIF($3::text, '')::uuid, NULLIF($4::text, '')::uuid, $5, $6, \
                 $7, $8, $9, $10, $11, ($12::float8)::numeric(4,2), 'prepared', \
                 now() + interval '10 minutes') \
         ON CONFLICT (proposal_id) DO NOTHING",
        &[
            &prop.proposal_id,
            &user_id,
            &tid,
            &pid,
            &prop.phone_number,
            &prop.contact_name,
            &prop.objective,
            &prop.extra_context,
            &prop.opening_line,
            &prop.opening_line_source,
            &prop.voice_id,
            &speed,
        ],
    )
    .await?;
    Ok(())
}

/// Loads an unexpired `prepared` proposal from PostgreSQL (e.g. across a gateway restart).
pub async fn load_prepared_proposal(
    pg: &PgClient,
    proposal_id: &str,
    user_id: i64,
) -> Result<Option<PstnCallProposal>, String> {
    ensure_pstn_schema(pg).await?;
    let rows = pg
        .query_params(
            "SELECT proposal_id, user_id, thread_id::text AS thread_id, \
             persona_id::text AS persona_id, phone_number, contact_name, \
             objective, extra_context, opening_line, opening_line_source, \
             voice_id, speech_speed::float8 AS speech_speed \
             FROM conversation.pstn_calls \
             WHERE proposal_id = $1 AND user_id = $2 AND status = 'prepared' \
               AND (expires_at IS NULL OR expires_at > now()) \
             LIMIT 1",
            &[&proposal_id, &user_id],
        )
        .await?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    Ok(Some(PstnCallProposal {
        proposal_id: row.get_str("proposal_id"),
        user_id: user_id.to_string(),
        thread_id: row.get("thread_id").map(ToString::to_string),
        persona_id: row.get("persona_id").map(ToString::to_string),
        phone_number: row.get_str("phone_number"),
        contact_name: row.get_str("contact_name"),
        objective: row.get_str("objective"),
        extra_context: row.get_str("extra_context"),
        opening_line: row.get_str("opening_line"),
        opening_line_source: row.get_str("opening_line_source"),
        voice_id: row.get_str("voice_id"),
        speed: row.get_f64("speech_speed").unwrap_or(1.0).clamp(0.5, 2.0),
        created_at: Instant::now(),
    }))
}

#[allow(clippy::too_many_arguments)]
pub async fn mark_call_started(
    pg: &PgClient,
    proposal_id: &str,
    call_id: &str,
    thread_id: &str,
    room_name: &str,
    driver_kind: &str,
    objective: &str,
    extra_context: &str,
    opening_line: &str,
    system_prompt_snapshot: &str,
) -> Result<(), String> {
    ensure_pstn_schema(pg).await?;
    let tid = uuid_param(Some(thread_id));
    pg.execute_params(
        "UPDATE conversation.pstn_calls \
         SET call_id = $1, thread_id = COALESCE(NULLIF($2::text, '')::uuid, thread_id), \
             room_name = $3, driver_kind = $4, objective = $5, extra_context = $6, \
             opening_line = $7, system_prompt_snapshot = $8, status = 'dialing', \
             started_at = now() \
         WHERE proposal_id = $9",
        &[
            &call_id,
            &tid,
            &room_name,
            &driver_kind,
            &objective,
            &extra_context,
            &opening_line,
            &system_prompt_snapshot,
            &proposal_id,
        ],
    )
    .await?;
    Ok(())
}

pub async fn mark_call_takeover(pg: &PgClient, call_id: &str, active: bool) -> Result<(), String> {
    ensure_pstn_schema(pg).await?;
    let next_status = if active { "human_takeover" } else { "active" };
    pg.execute_params(
        "UPDATE conversation.pstn_calls \
         SET human_takeover_used = (human_takeover_used OR $1), status = $2 \
         WHERE call_id = $3 AND status NOT IN ('ended', 'failed')",
        &[&active, &next_status, &call_id],
    )
    .await?;
    let label = if active { "机主接管通话" } else { "交回 AI 继续通话" };
    let _ = append_call_event(pg, call_id, "takeover", "owner", label, "{}").await;
    Ok(())
}

pub async fn append_call_dtmf(pg: &PgClient, call_id: &str, digits: &str) -> Result<(), String> {
    ensure_pstn_schema(pg).await?;
    let clean: String = digits.trim().chars().take(16).collect();
    if clean.is_empty() {
        return Ok(());
    }
    pg.execute_params(
        "UPDATE conversation.pstn_calls \
         SET dtmf_history = left(dtmf_history || $1, 64) \
         WHERE call_id = $2",
        &[&clean, &call_id],
    )
    .await?;
    let _ = append_call_event(pg, call_id, "dtmf", "owner", &clean, "{}").await;
    Ok(())
}

pub async fn mark_call_ended(
    pg: &PgClient,
    call_id: &str,
    state: &str,
    reason: &str,
    duration_ms: u64,
    turn_count: usize,
    summary: &str,
) -> Result<bool, String> {
    ensure_pstn_schema(pg).await?;
    let final_status = if state == "failed" { "failed" } else { "ended" };
    let dur_i64 = i64::try_from(duration_ms).unwrap_or(i64::MAX);
    let turns_i32 = i32::try_from(turn_count).unwrap_or(i32::MAX);
    let clean_reason: String = reason.trim().chars().take(64).collect();
    let updated = pg
        .query_params(
            "UPDATE conversation.pstn_calls \
             SET status = $1, end_reason = $2, duration_ms = GREATEST(duration_ms, $3), \
                 turn_count = GREATEST(turn_count, $4), summary = $5, ended_at = now() \
             WHERE call_id = $6 AND ended_at IS NULL \
             RETURNING id::text AS id",
            &[
                &final_status,
                &clean_reason,
                &dur_i64,
                &turns_i32,
                &summary,
                &call_id,
            ],
        )
        .await?;
    let claimed = !updated.is_empty();
    if claimed {
        let meta = serde_json::json!({
            "state": final_status,
            "reason": clean_reason,
            "duration_ms": dur_i64,
        })
        .to_string();
        let _ = append_call_event(pg, call_id, "state_change", "system", final_status, &meta).await;
    }
    Ok(claimed)
}

pub async fn count_recent_calls_for_rate_limit(
    pg: &PgClient,
    user_id: i64,
) -> Result<(i64, i64), String> {
    ensure_pstn_schema(pg).await?;
    let rows = pg
        .query_params(
            "SELECT \
               COUNT(*) FILTER (WHERE started_at >= now() - interval '1 minute')::bigint AS per_min, \
               COUNT(*) FILTER (WHERE started_at >= now() - interval '1 hour')::bigint AS per_hour \
             FROM conversation.pstn_calls \
             WHERE user_id = $1 AND started_at IS NOT NULL",
            &[&user_id],
        )
        .await?;
    let row = rows.first();
    Ok((
        row.and_then(|r| r.get_i64("per_min")).unwrap_or(0),
        row.and_then(|r| r.get_i64("per_hour")).unwrap_or(0),
    ))
}

pub async fn find_call_by_call_id(
    pg: &PgClient,
    call_id: &str,
) -> Result<Option<ActivePstnCallRecord>, String> {
    ensure_pstn_schema(pg).await?;
    let rows = pg
        .query_params(
            "SELECT call_id, user_id, thread_id::text AS thread_id, room_name, \
             phone_number, contact_name, objective, (ended_at IS NOT NULL) AS is_ended \
             FROM conversation.pstn_calls WHERE call_id = $1 LIMIT 1",
            &[&call_id],
        )
        .await?;
    let Some(r) = rows.first() else {
        return Ok(None);
    };
    Ok(Some(ActivePstnCallRecord {
        call_id: r.get_str("call_id"),
        user_id: r.get_i64("user_id").map(|u| u.to_string()).unwrap_or_default(),
        thread_id: r.get_str("thread_id"),
        room_name: r.get_str("room_name"),
        phone_number: r.get_str("phone_number"),
        contact_name: r.get_str("contact_name"),
        objective: r.get_str("objective"),
        summary_archived: r.get_bool("is_ended"),
    }))
}

pub async fn append_call_event(
    pg: &PgClient,
    call_id: &str,
    event_type: &str,
    speaker: &str,
    content: &str,
    metadata_json: &str,
) -> Result<(), String> {
    ensure_pstn_schema(pg).await?;
    pg.execute_params(
        "INSERT INTO conversation.pstn_call_events \
         (call_record_id, seq, event_type, speaker, content, metadata, offset_ms) \
         SELECT c.id, \
                COALESCE((SELECT MAX(e.seq) FROM conversation.pstn_call_events e WHERE e.call_record_id = c.id), 0) + 1, \
                $2, $3, $4, $5::jsonb, \
                GREATEST(0, COALESCE(EXTRACT(EPOCH FROM (now() - COALESCE(c.answered_at, c.started_at, c.created_at))) * 1000, 0)::int) \
         FROM conversation.pstn_calls c \
         WHERE c.call_id = $1",
        &[&call_id, &event_type, &speaker, &content, &metadata_json],
    )
    .await?;
    Ok(())
}

pub async fn touch_contact_call_stats(
    pg: &PgClient,
    user_id: i64,
    phone_number: &str,
) -> Result<(), String> {
    ensure_pstn_schema(pg).await?;
    pg.execute_params(
        "UPDATE identity.pstn_contacts \
         SET call_count = call_count + 1, last_called_at = now() \
         WHERE user_id = $1 AND phone_number = $2",
        &[&user_id, &phone_number],
    )
    .await?;
    Ok(())
}

pub async fn list_recent_calls(
    pg: &PgClient,
    user_id: i64,
    limit: i64,
) -> Result<Vec<PersistedCallItem>, String> {
    ensure_pstn_schema(pg).await?;
    let lim = limit.clamp(1, 100);
    let rows = pg
        .query_params(
            "SELECT id::text AS id, proposal_id, call_id, thread_id::text AS thread_id, \
             phone_number, contact_name, objective, opening_line, opening_line_source, \
             driver_kind, status, end_reason, summary, dtmf_history, \
             human_takeover_used, turn_count, duration_ms, \
             recording_status, recording_duration_ms, recording_size_bytes, \
             created_at, ended_at \
             FROM conversation.pstn_calls \
             WHERE user_id = $1 AND status NOT IN ('prepared', 'expired') \
             ORDER BY created_at DESC \
             LIMIT $2",
            &[&user_id, &lim],
        )
        .await?;
    Ok(rows
        .iter()
        .map(super::recording_store::row_to_persisted_call_item)
        .collect())
}
