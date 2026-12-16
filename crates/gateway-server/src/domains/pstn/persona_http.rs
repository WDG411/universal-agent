//! HTTP handlers for `/api/pstn/persona` and `/api/pstn/calls` persistence endpoints.

use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_opt_string, json_string, parse_json};

use super::store::{
    get_default_persona, list_recent_calls, upsert_default_persona, PstnPersona, UpsertPersonaInput,
};

pub(super) fn format_persona_json(p: &PstnPersona) -> String {
    format!(
        r#"{{"id":{},"name":{},"self_name":{},"speaking_style":{},"background":{},"default_voice_id":{},"default_speed":{:.2},"is_default":{},"updated_at":{}}}"#,
        json_opt_string(p.id.as_deref()),
        json_string(&p.name),
        json_string(&p.self_name),
        json_string(&p.speaking_style),
        json_string(&p.background),
        json_string(&p.default_voice_id),
        p.default_speed,
        p.is_default,
        json_opt_string(p.updated_at.as_deref()),
    )
}

impl GatewayApp {
    pub(super) async fn load_user_pstn_persona(
        &self,
        user_id: &str,
        persona_id: Option<&str>,
    ) -> PstnPersona {
        let (Some(ref pg), Ok(uid)) = (self.pg.as_ref(), user_id.trim().parse::<i64>()) else {
            return PstnPersona::empty_default();
        };
        if let Some(pid) = persona_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Ok(Some(found)) = super::assets_store::get_persona_by_id(pg, uid, pid).await {
                return found;
            }
        }
        get_default_persona(pg, uid)
            .await
            .unwrap_or_else(|_| PstnPersona::empty_default())
    }

    pub(super) async fn handle_pstn_get_persona(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let Some(ref pg) = self.pg else {
            return HttpResponse::json(200, format_persona_json(&PstnPersona::empty_default()));
        };
        let Ok(uid) = principal.user_id.trim().parse::<i64>() else {
            return HttpResponse::error(400, "INVALID_USER_ID", "无效用户 ID");
        };
        match get_default_persona(pg, uid).await {
            Ok(persona) => HttpResponse::json(200, format_persona_json(&persona)),
            Err(err) => HttpResponse::error(500, "PSTN_PERSONA_LOAD_FAILED", &err),
        }
    }

    pub(super) async fn handle_pstn_save_persona(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let Some(ref pg) = self.pg else {
            return HttpResponse::error(503, "PG_UNAVAILABLE", "数据库不可用");
        };
        let Ok(uid) = principal.user_id.trim().parse::<i64>() else {
            return HttpResponse::error(400, "INVALID_USER_ID", "无效用户 ID");
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };

        let speed = json
            .get_f64("default_speed")
            .unwrap_or(1.0)
            .clamp(0.5, 2.0);
        let input = UpsertPersonaInput {
            name: json.get_str("name").unwrap_or("默认分身").to_string(),
            self_name: json.get_str("self_name").unwrap_or("").to_string(),
            speaking_style: json.get_str("speaking_style").unwrap_or("").to_string(),
            background: json.get_str("background").unwrap_or("").to_string(),
            default_voice_id: json.get_str("default_voice_id").unwrap_or("").to_string(),
            default_speed: speed,
        };

        match upsert_default_persona(pg, uid, &input).await {
            Ok(persona) => HttpResponse::json(200, format_persona_json(&persona)),
            Err(err) => HttpResponse::error(500, "PSTN_PERSONA_SAVE_FAILED", &err),
        }
    }

    pub(super) async fn handle_pstn_list_calls(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let Some(ref pg) = self.pg else {
            return HttpResponse::json(200, "[]".to_string());
        };
        let Ok(uid) = principal.user_id.trim().parse::<i64>() else {
            return HttpResponse::error(400, "INVALID_USER_ID", "无效用户 ID");
        };
        match list_recent_calls(pg, uid, 50).await {
            Ok(items) => {
                let rows: Vec<String> = items
                    .iter()
                    .map(|c| {
                        format!(
                            r#"{{"id":{},"proposal_id":{},"call_id":{},"thread_id":{},"phone_number":{},"contact_name":{},"objective":{},"opening_line":{},"opening_line_source":{},"driver_kind":{},"status":{},"end_reason":{},"summary":{},"dtmf_history":{},"human_takeover_used":{},"turn_count":{},"duration_ms":{},"created_at":{},"ended_at":{}}}"#,
                            json_string(&c.id),
                            json_string(&c.proposal_id),
                            json_opt_string(c.call_id.as_deref()),
                            json_opt_string(c.thread_id.as_deref()),
                            json_string(&c.phone_number),
                            json_string(&c.contact_name),
                            json_string(&c.objective),
                            json_string(&c.opening_line),
                            json_string(&c.opening_line_source),
                            json_string(&c.driver_kind),
                            json_string(&c.status),
                            json_string(&c.end_reason),
                            json_string(&c.summary),
                            json_string(&c.dtmf_history),
                            c.human_takeover_used,
                            c.turn_count,
                            c.duration_ms,
                            json_string(&c.created_at),
                            json_opt_string(c.ended_at.as_deref()),
                        )
                    })
                    .collect();
                HttpResponse::json(200, format!("[{}]", rows.join(",")))
            }
            Err(err) => HttpResponse::error(500, "PSTN_CALLS_LIST_FAILED", &err),
        }
    }
}
