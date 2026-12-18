//! HTTP handlers for multi-persona (`/api/pstn/personas*`), call templates
//! (`/api/pstn/templates*`), and contact notes (`/api/pstn/contacts*`).

use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_opt_string, json_string, parse_json};

use super::assets_store::{
    delete_contact, delete_persona, delete_template, list_contacts, list_personas, list_templates,
    save_contact, save_persona, save_template, PstnCallTemplate, PstnContact, SaveContactInput,
    SavePersonaInput, SaveTemplateInput,
};
use super::persona_http::format_persona_json;
use super::policy::validate_and_normalize_pstn_number;

fn format_template_json(t: &PstnCallTemplate) -> String {
    format!(
        r#"{{"id":{},"title":{},"objective_template":{},"opening_line_template":{},"extra_context":{},"persona_id":{},"sort_order":{},"updated_at":{}}}"#,
        json_string(&t.id),
        json_string(&t.title),
        json_string(&t.objective_template),
        json_string(&t.opening_line_template),
        json_string(&t.extra_context),
        json_opt_string(t.persona_id.as_deref()),
        t.sort_order,
        json_string(&t.updated_at),
    )
}

fn format_contact_json(c: &PstnContact) -> String {
    format!(
        r#"{{"id":{},"display_name":{},"phone_number":{},"nickname":{},"relationship":{},"preferred_persona_id":{},"profile_background":{},"communication_tips":{},"notes":{},"call_count":{},"last_called_at":{},"updated_at":{}}}"#,
        json_string(&c.id),
        json_string(&c.display_name),
        json_string(&c.phone_number),
        json_string(&c.nickname),
        json_string(&c.relationship),
        json_opt_string(c.preferred_persona_id.as_deref()),
        json_string(&c.profile_background),
        json_string(&c.communication_tips),
        json_string(&c.notes),
        c.call_count,
        json_opt_string(c.last_called_at.as_deref()),
        json_string(&c.updated_at),
    )
}

impl GatewayApp {
    pub(super) async fn handle_pstn_list_personas(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let (Some(ref pg), Ok(uid)) = (self.pg.as_ref(), principal.user_id.trim().parse::<i64>())
        else {
            return HttpResponse::json(200, "[]".to_string());
        };
        match list_personas(pg, uid).await {
            Ok(items) => {
                let rows: Vec<String> = items.iter().map(format_persona_json).collect();
                HttpResponse::json(200, format!("[{}]", rows.join(",")))
            }
            Err(err) => HttpResponse::error(500, "PSTN_PERSONAS_LIST_FAILED", &err),
        }
    }

    pub(super) async fn handle_pstn_upsert_persona(&self, req: &HttpRequest) -> HttpResponse {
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
        let input = SavePersonaInput {
            id: json
                .get_str("id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            name: json.get_str("name").unwrap_or("默认分身").to_string(),
            self_name: json.get_str("self_name").unwrap_or("").to_string(),
            speaking_style: json.get_str("speaking_style").unwrap_or("").to_string(),
            background: json.get_str("background").unwrap_or("").to_string(),
            default_voice_id: json.get_str("default_voice_id").unwrap_or("").to_string(),
            default_speed: json.get_f64("default_speed").unwrap_or(1.0).clamp(0.5, 2.0),
            is_default: json.get_bool("is_default").unwrap_or(false),
        };
        match save_persona(pg, uid, &input).await {
            Ok(p) => HttpResponse::json(200, format_persona_json(&p)),
            Err(err) => HttpResponse::error(400, "PSTN_PERSONA_SAVE_FAILED", &err),
        }
    }

    pub(super) async fn handle_pstn_delete_persona(&self, req: &HttpRequest) -> HttpResponse {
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
        let id = json.get_str("id").unwrap_or("").trim();
        match delete_persona(pg, uid, id).await {
            Ok(true) => HttpResponse::json(200, r#"{"ok":true,"deleted":true}"#.to_string()),
            Ok(false) => HttpResponse::error(404, "NOT_FOUND", "分身档案不存在或无权删除"),
            Err(err) => HttpResponse::error(400, "PSTN_PERSONA_DELETE_FAILED", &err),
        }
    }

    pub(super) async fn handle_pstn_list_templates(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let (Some(ref pg), Ok(uid)) = (self.pg.as_ref(), principal.user_id.trim().parse::<i64>())
        else {
            return HttpResponse::json(200, "[]".to_string());
        };
        match list_templates(pg, uid).await {
            Ok(items) => {
                let rows: Vec<String> = items.iter().map(format_template_json).collect();
                HttpResponse::json(200, format!("[{}]", rows.join(",")))
            }
            Err(err) => HttpResponse::error(500, "PSTN_TEMPLATES_LIST_FAILED", &err),
        }
    }

    pub(super) async fn handle_pstn_save_template(&self, req: &HttpRequest) -> HttpResponse {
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
        let input = SaveTemplateInput {
            id: json
                .get_str("id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            title: json.get_str("title").unwrap_or("").to_string(),
            objective_template: json.get_str("objective_template").unwrap_or("").to_string(),
            opening_line_template: json
                .get_str("opening_line_template")
                .unwrap_or("")
                .to_string(),
            extra_context: json.get_str("extra_context").unwrap_or("").to_string(),
            persona_id: json
                .get_str("persona_id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            sort_order: json.get_i64("sort_order").unwrap_or(0).clamp(-999, 999) as i32,
        };
        match save_template(pg, uid, &input).await {
            Ok(t) => HttpResponse::json(200, format_template_json(&t)),
            Err(err) => HttpResponse::error(400, "PSTN_TEMPLATE_SAVE_FAILED", &err),
        }
    }

    pub(super) async fn handle_pstn_delete_template(&self, req: &HttpRequest) -> HttpResponse {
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
        let id = json.get_str("id").unwrap_or("").trim();
        match delete_template(pg, uid, id).await {
            Ok(true) => HttpResponse::json(200, r#"{"ok":true,"deleted":true}"#.to_string()),
            Ok(false) => HttpResponse::error(404, "NOT_FOUND", "场景模板不存在或无权删除"),
            Err(err) => HttpResponse::error(400, "PSTN_TEMPLATE_DELETE_FAILED", &err),
        }
    }

    pub(super) async fn handle_pstn_list_contacts(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let (Some(ref pg), Ok(uid)) = (self.pg.as_ref(), principal.user_id.trim().parse::<i64>())
        else {
            return HttpResponse::json(200, "[]".to_string());
        };
        match list_contacts(pg, uid).await {
            Ok(items) => {
                let rows: Vec<String> = items.iter().map(format_contact_json).collect();
                HttpResponse::json(200, format!("[{}]", rows.join(",")))
            }
            Err(err) => HttpResponse::error(500, "PSTN_CONTACTS_LIST_FAILED", &err),
        }
    }

    pub(super) async fn handle_pstn_save_contact(&self, req: &HttpRequest) -> HttpResponse {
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
        let raw_phone = json.get_str("phone_number").unwrap_or("").trim();
        let phone_number = match validate_and_normalize_pstn_number(raw_phone) {
            Ok(n) => n,
            Err((code, err_code, msg)) => return HttpResponse::error(code, err_code, &msg),
        };
        let input = SaveContactInput {
            id: json
                .get_str("id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            display_name: json.get_str("display_name").unwrap_or("").to_string(),
            phone_number,
            nickname: json.get_str("nickname").unwrap_or("").to_string(),
            relationship: json.get_str("relationship").unwrap_or("").to_string(),
            preferred_persona_id: json
                .get_str("preferred_persona_id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string),
            profile_background: json.get_str("profile_background").unwrap_or("").to_string(),
            communication_tips: json.get_str("communication_tips").unwrap_or("").to_string(),
            notes: json.get_str("notes").unwrap_or("").to_string(),
        };
        match save_contact(pg, uid, &input).await {
            Ok(c) => HttpResponse::json(200, format_contact_json(&c)),
            Err(err) => HttpResponse::error(400, "PSTN_CONTACT_SAVE_FAILED", &err),
        }
    }

    pub(super) async fn handle_pstn_delete_contact(&self, req: &HttpRequest) -> HttpResponse {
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
        let id = json.get_str("id").unwrap_or("").trim();
        match delete_contact(pg, uid, id).await {
            Ok(true) => HttpResponse::json(200, r#"{"ok":true,"deleted":true}"#.to_string()),
            Ok(false) => HttpResponse::error(404, "NOT_FOUND", "联系人不存在或无权删除"),
            Err(err) => HttpResponse::error(400, "PSTN_CONTACT_DELETE_FAILED", &err),
        }
    }
}
