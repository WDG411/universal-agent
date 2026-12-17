//! PostgreSQL CRUD for PSTN reusable user assets:
//! - Multi-persona profiles (`identity.user_pstn_personas`)
//! - Quick call scenario templates (`identity.pstn_call_templates`)
//! - Contact notes & relationship memory (`identity.pstn_contacts`)

use crate::pg::{PgClient, PgRow};

use super::store::{ensure_pstn_schema, row_to_persona, uuid_param, PstnPersona};

#[derive(Debug, Clone)]
pub struct SavePersonaInput {
    pub id: Option<String>,
    pub name: String,
    pub self_name: String,
    pub speaking_style: String,
    pub background: String,
    pub default_voice_id: String,
    pub default_speed: f64,
    pub is_default: bool,
}

#[derive(Debug, Clone)]
pub struct PstnCallTemplate {
    pub id: String,
    pub title: String,
    pub objective_template: String,
    pub opening_line_template: String,
    pub extra_context: String,
    pub persona_id: Option<String>,
    pub sort_order: i64,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct SaveTemplateInput {
    pub id: Option<String>,
    pub title: String,
    pub objective_template: String,
    pub opening_line_template: String,
    pub extra_context: String,
    pub persona_id: Option<String>,
    pub sort_order: i32,
}

#[derive(Debug, Clone)]
pub struct PstnContact {
    pub id: String,
    pub display_name: String,
    pub phone_number: String,
    pub nickname: String,
    pub relationship: String,
    pub preferred_persona_id: Option<String>,
    pub profile_background: String,
    pub communication_tips: String,
    pub notes: String,
    pub call_count: i64,
    pub last_called_at: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct SaveContactInput {
    pub id: Option<String>,
    pub display_name: String,
    pub phone_number: String,
    pub nickname: String,
    pub relationship: String,
    pub preferred_persona_id: Option<String>,
    pub profile_background: String,
    pub communication_tips: String,
    pub notes: String,
}

fn row_to_template(r: &PgRow) -> PstnCallTemplate {
    PstnCallTemplate {
        id: r.get_str("id"),
        title: r.get_str("title"),
        objective_template: r.get_str("objective_template"),
        opening_line_template: r.get_str("opening_line_template"),
        extra_context: r.get_str("extra_context"),
        persona_id: r.get("persona_id").map(ToString::to_string),
        sort_order: r.get_i64("sort_order").unwrap_or(0),
        updated_at: r.get_str("updated_at"),
    }
}

fn row_to_contact(r: &PgRow) -> PstnContact {
    PstnContact {
        id: r.get_str("id"),
        display_name: r.get_str("display_name"),
        phone_number: r.get_str("phone_number"),
        nickname: r.get_str("nickname"),
        relationship: r.get_str("relationship"),
        preferred_persona_id: r.get("preferred_persona_id").map(ToString::to_string),
        profile_background: r.get_str("profile_background"),
        communication_tips: r.get_str("communication_tips"),
        notes: r.get_str("notes"),
        call_count: r.get_i64("call_count").unwrap_or(0),
        last_called_at: r.get("last_called_at").map(ToString::to_string),
        updated_at: r.get_str("updated_at"),
    }
}

pub async fn list_personas(pg: &PgClient, user_id: i64) -> Result<Vec<PstnPersona>, String> {
    ensure_pstn_schema(pg).await?;
    let rows = pg
        .query_params(
            "SELECT id::text AS id, name, self_name, speaking_style, background, \
             default_voice_id, default_speed::float8 AS default_speed, is_default, updated_at \
             FROM identity.user_pstn_personas \
             WHERE user_id = $1 \
             ORDER BY is_default DESC, updated_at DESC \
             LIMIT 20",
            &[&user_id],
        )
        .await?;
    Ok(rows.iter().map(row_to_persona).collect())
}

pub async fn get_persona_by_id(
    pg: &PgClient,
    user_id: i64,
    persona_id: &str,
) -> Result<Option<PstnPersona>, String> {
    ensure_pstn_schema(pg).await?;
    let pid = uuid_param(Some(persona_id));
    if pid.is_empty() {
        return Ok(None);
    }
    let rows = pg
        .query_params(
            "SELECT id::text AS id, name, self_name, speaking_style, background, \
             default_voice_id, default_speed::float8 AS default_speed, is_default, updated_at \
             FROM identity.user_pstn_personas \
             WHERE user_id = $1 AND id = $2::uuid \
             LIMIT 1",
            &[&user_id, &pid],
        )
        .await?;
    Ok(rows.first().map(row_to_persona))
}

pub async fn save_persona(
    pg: &PgClient,
    user_id: i64,
    input: &SavePersonaInput,
) -> Result<PstnPersona, String> {
    ensure_pstn_schema(pg).await?;
    let name: String = if input.name.trim().is_empty() {
        "默认分身".to_string()
    } else {
        input.name.trim().chars().take(64).collect()
    };
    let self_name: String = input.self_name.trim().chars().take(64).collect();
    let speaking_style: String = input.speaking_style.trim().chars().take(120).collect();
    let background: String = input.background.trim().chars().take(2000).collect();
    let default_voice_id: String = input.default_voice_id.trim().chars().take(120).collect();
    let default_speed = input.default_speed.clamp(0.5, 2.0);

    let existing_count = pg
        .query_params(
            "SELECT COUNT(*)::bigint AS cnt FROM identity.user_pstn_personas WHERE user_id = $1",
            &[&user_id],
        )
        .await?
        .first()
        .and_then(|r| r.get_i64("cnt"))
        .unwrap_or(0);
    let make_default = input.is_default || existing_count == 0;
    if make_default {
        pg.execute_params(
            "UPDATE identity.user_pstn_personas SET is_default = false \
             WHERE user_id = $1 AND is_default = true",
            &[&user_id],
        )
        .await?;
    }

    let pid = uuid_param(input.id.as_deref());
    let rows = if !pid.is_empty() {
        pg.query_params(
            "UPDATE identity.user_pstn_personas \
             SET name = $1, self_name = $2, speaking_style = $3, background = $4, \
                 default_voice_id = $5, default_speed = ($6::float8)::numeric(4,2), \
                 is_default = $7 \
             WHERE id = $8::uuid AND user_id = $9 \
             RETURNING id::text AS id, name, self_name, speaking_style, background, \
                       default_voice_id, default_speed::float8 AS default_speed, is_default, updated_at",
            &[
                &name,
                &self_name,
                &speaking_style,
                &background,
                &default_voice_id,
                &default_speed,
                &make_default,
                &pid,
                &user_id,
            ],
        )
        .await?
    } else {
        pg.query_params(
            "INSERT INTO identity.user_pstn_personas \
             (user_id, name, self_name, speaking_style, background, default_voice_id, default_speed, is_default) \
             VALUES ($1, $2, $3, $4, $5, $6, ($7::float8)::numeric(4,2), $8) \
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
                &make_default,
            ],
        )
        .await?
    };

    rows.first()
        .map(row_to_persona)
        .ok_or_else(|| "分身档案不存在或无权修改".to_string())
}

pub async fn delete_persona(pg: &PgClient, user_id: i64, id: &str) -> Result<bool, String> {
    ensure_pstn_schema(pg).await?;
    let pid = uuid_param(Some(id));
    if pid.is_empty() {
        return Err("无效分身 ID".to_string());
    }
    let deleted = pg
        .query_params(
            "DELETE FROM identity.user_pstn_personas \
             WHERE id = $1::uuid AND user_id = $2 \
             RETURNING is_default",
            &[&pid, &user_id],
        )
        .await?;
    if let Some(row) = deleted.first() {
        if row.get_bool("is_default") {
            let _ = pg
                .execute_params(
                    "UPDATE identity.user_pstn_personas \
                     SET is_default = true \
                     WHERE id = (SELECT id FROM identity.user_pstn_personas WHERE user_id = $1 ORDER BY updated_at DESC LIMIT 1)",
                    &[&user_id],
                )
                .await;
        }
        return Ok(true);
    }
    Ok(false)
}

pub async fn list_templates(pg: &PgClient, user_id: i64) -> Result<Vec<PstnCallTemplate>, String> {
    ensure_pstn_schema(pg).await?;
    let rows = pg
        .query_params(
            "SELECT id::text AS id, title, objective_template, opening_line_template, \
             extra_context, persona_id::text AS persona_id, sort_order, updated_at \
             FROM identity.pstn_call_templates \
             WHERE user_id = $1 \
             ORDER BY sort_order ASC, updated_at DESC \
             LIMIT 30",
            &[&user_id],
        )
        .await?;
    Ok(rows.iter().map(row_to_template).collect())
}

pub async fn save_template(
    pg: &PgClient,
    user_id: i64,
    input: &SaveTemplateInput,
) -> Result<PstnCallTemplate, String> {
    ensure_pstn_schema(pg).await?;
    let title: String = input.title.trim().chars().take(80).collect();
    let objective: String = input.objective_template.trim().chars().take(500).collect();
    if title.is_empty() || objective.is_empty() {
        return Err("模板标题和沟通目标不能为空".to_string());
    }
    let opening: String = input.opening_line_template.trim().chars().take(200).collect();
    let extra: String = input.extra_context.trim().chars().take(500).collect();
    let pid = uuid_param(input.persona_id.as_deref());
    let tid = uuid_param(input.id.as_deref());

    let rows = if !tid.is_empty() {
        pg.query_params(
            "UPDATE identity.pstn_call_templates \
             SET title = $1, objective_template = $2, opening_line_template = $3, \
                 extra_context = $4, persona_id = NULLIF($5::text, '')::uuid, sort_order = $6 \
             WHERE id = $7::uuid AND user_id = $8 \
             RETURNING id::text AS id, title, objective_template, opening_line_template, \
                       extra_context, persona_id::text AS persona_id, sort_order, updated_at",
            &[
                &title,
                &objective,
                &opening,
                &extra,
                &pid,
                &input.sort_order,
                &tid,
                &user_id,
            ],
        )
        .await?
    } else {
        pg.query_params(
            "INSERT INTO identity.pstn_call_templates \
             (user_id, title, objective_template, opening_line_template, extra_context, persona_id, sort_order) \
             VALUES ($1, $2, $3, $4, $5, NULLIF($6::text, '')::uuid, $7) \
             RETURNING id::text AS id, title, objective_template, opening_line_template, \
                       extra_context, persona_id::text AS persona_id, sort_order, updated_at",
            &[
                &user_id,
                &title,
                &objective,
                &opening,
                &extra,
                &pid,
                &input.sort_order,
            ],
        )
        .await?
    };

    rows.first()
        .map(row_to_template)
        .ok_or_else(|| "模板不存在或无权修改".to_string())
}

pub async fn delete_template(pg: &PgClient, user_id: i64, id: &str) -> Result<bool, String> {
    ensure_pstn_schema(pg).await?;
    let tid = uuid_param(Some(id));
    if tid.is_empty() {
        return Err("无效模板 ID".to_string());
    }
    let n = pg
        .execute_params(
            "DELETE FROM identity.pstn_call_templates WHERE id = $1::uuid AND user_id = $2",
            &[&tid, &user_id],
        )
        .await?;
    Ok(n > 0)
}

pub async fn list_contacts(pg: &PgClient, user_id: i64) -> Result<Vec<PstnContact>, String> {
    ensure_pstn_schema(pg).await?;
    let rows = pg
        .query_params(
            "SELECT id::text AS id, display_name, phone_number, nickname, relationship, \
             preferred_persona_id::text AS preferred_persona_id, profile_background, \
             communication_tips, notes, call_count, last_called_at, updated_at \
             FROM identity.pstn_contacts \
             WHERE user_id = $1 \
             ORDER BY last_called_at DESC NULLS LAST, updated_at DESC \
             LIMIT 100",
            &[&user_id],
        )
        .await?;
    Ok(rows.iter().map(row_to_contact).collect())
}

pub async fn find_contact_by_phone(
    pg: &PgClient,
    user_id: i64,
    phone_number: &str,
) -> Result<Option<PstnContact>, String> {
    ensure_pstn_schema(pg).await?;
    let rows = pg
        .query_params(
            "SELECT id::text AS id, display_name, phone_number, nickname, relationship, \
             preferred_persona_id::text AS preferred_persona_id, profile_background, \
             communication_tips, notes, call_count, last_called_at, updated_at \
             FROM identity.pstn_contacts \
             WHERE user_id = $1 AND phone_number = $2 \
             LIMIT 1",
            &[&user_id, &phone_number],
        )
        .await?;
    Ok(rows.first().map(row_to_contact))
}

pub async fn save_contact(
    pg: &PgClient,
    user_id: i64,
    input: &SaveContactInput,
) -> Result<PstnContact, String> {
    ensure_pstn_schema(pg).await?;
    let display_name: String = input.display_name.trim().chars().take(80).collect();
    let phone_number: String = input.phone_number.trim().chars().take(32).collect();
    if display_name.is_empty() || phone_number.is_empty() {
        return Err("联系人姓名与电话号码不能为空".to_string());
    }
    let nickname: String = input.nickname.trim().chars().take(64).collect();
    let relationship: String = input.relationship.trim().chars().take(40).collect();
    let profile_background: String = input.profile_background.trim().chars().take(2000).collect();
    let communication_tips: String = input.communication_tips.trim().chars().take(1000).collect();
    let notes: String = input.notes.trim().chars().take(1000).collect();
    let pid = uuid_param(input.preferred_persona_id.as_deref());
    let cid = uuid_param(input.id.as_deref());

    let rows = if !cid.is_empty() {
        pg.query_params(
            "UPDATE identity.pstn_contacts \
             SET display_name = $1, phone_number = $2, nickname = $3, relationship = $4, \
                 preferred_persona_id = NULLIF($5::text, '')::uuid, profile_background = $6, \
                 communication_tips = $7, notes = $8 \
             WHERE id = $9::uuid AND user_id = $10 \
             RETURNING id::text AS id, display_name, phone_number, nickname, relationship, \
                       preferred_persona_id::text AS preferred_persona_id, profile_background, \
                       communication_tips, notes, call_count, last_called_at, updated_at",
            &[
                &display_name,
                &phone_number,
                &nickname,
                &relationship,
                &pid,
                &profile_background,
                &communication_tips,
                &notes,
                &cid,
                &user_id,
            ],
        )
        .await?
    } else {
        pg.query_params(
            "INSERT INTO identity.pstn_contacts \
             (user_id, display_name, phone_number, nickname, relationship, preferred_persona_id, profile_background, communication_tips, notes) \
             VALUES ($1, $2, $3, $4, $5, NULLIF($6::text, '')::uuid, $7, $8, $9) \
             ON CONFLICT (user_id, phone_number) DO UPDATE \
             SET display_name = EXCLUDED.display_name, \
                 nickname = EXCLUDED.nickname, \
                 relationship = EXCLUDED.relationship, \
                 preferred_persona_id = EXCLUDED.preferred_persona_id, \
                 profile_background = EXCLUDED.profile_background, \
                 communication_tips = EXCLUDED.communication_tips, \
                 notes = EXCLUDED.notes \
             RETURNING id::text AS id, display_name, phone_number, nickname, relationship, \
                       preferred_persona_id::text AS preferred_persona_id, profile_background, \
                       communication_tips, notes, call_count, last_called_at, updated_at",
            &[
                &user_id,
                &display_name,
                &phone_number,
                &nickname,
                &relationship,
                &pid,
                &profile_background,
                &communication_tips,
                &notes,
            ],
        )
        .await?
    };

    rows.first()
        .map(row_to_contact)
        .ok_or_else(|| "联系人不存在或无权修改".to_string())
}

pub async fn delete_contact(pg: &PgClient, user_id: i64, id: &str) -> Result<bool, String> {
    ensure_pstn_schema(pg).await?;
    let cid = uuid_param(Some(id));
    if cid.is_empty() {
        return Err("无效联系人 ID".to_string());
    }
    let n = pg
        .execute_params(
            "DELETE FROM identity.pstn_contacts WHERE id = $1::uuid AND user_id = $2",
            &[&cid, &user_id],
        )
        .await?;
    Ok(n > 0)
}
