//! Knowledge base/document CRUD and encrypted MinerU settings handlers for [`GatewayApp`].

use super::{doc_dto_json, parse_pg_uid, resolve_settings_token_update, SettingsTokenUpdate};
use crate::crypto::{parse_client_pubkey_header, wrap_optional_secret};
use crate::http::{format_unix_iso, GatewayApp, HttpRequest, HttpResponse};
use crate::json::{json_opt_string, parse_json};
use crate::modules::knowledge_pg;

fn ensure_document_deletable(status: &str) -> Result<(), &'static str> {
    if status.trim().eq_ignore_ascii_case("processing") {
        Err("文档正在入库处理中，请等待完成或失败后再删除")
    } else {
        Ok(())
    }
}

fn format_knowledge_settings_json(
    has_mineru_token: bool,
    sealed_token: Option<&str>,
    updated_at: i64,
) -> String {
    let updated_iso = if updated_at > 0 {
        Some(format_unix_iso(updated_at))
    } else {
        None
    };
    format!(
        r#"{{"has_mineru_token":{},"mineru_token":{},"updated_at":{}}}"#,
        has_mineru_token,
        json_opt_string(sealed_token),
        json_opt_string(updated_iso.as_deref()),
    )
}

impl GatewayApp {
    pub(crate) async fn handle_delete_knowledge_base(
        &self,
        req: &HttpRequest,
        kb_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Some(ref pg) = self.pg {
            let uid = match parse_pg_uid(&principal.user_id) {
                Ok(u) => u,
                Err(resp) => return resp,
            };
            let object_keys: Vec<String> = knowledge_pg::list_documents(pg, uid, kb_id)
                .await
                .unwrap_or_default()
                .into_iter()
                .map(|d| d.storage_path)
                .filter(|s| !s.trim().is_empty())
                .collect();
            let event_key = format!("cleanup:kb:{}", kb_id);
            let cleanup_json = self.build_resource_cleanup_payload_json(
                &event_key,
                object_keys,
                None,
                Some(kb_id.to_string()),
            );
            match knowledge_pg::delete_base_with_outbox(
                pg,
                uid,
                kb_id,
                Some((
                    &event_key,
                    crate::infra::rabbitmq_worker::QUEUE_RESOURCE_CLEANUP,
                    &cleanup_json,
                )),
            )
            .await
            {
                Ok(true) => HttpResponse::json(200, r#"{"deleted":true}"#.to_string()),
                Ok(false) => HttpResponse::error(404, "NOT_FOUND", "knowledge base not found"),
                Err(e) => HttpResponse::error(500, "KB_DELETE_FAILED", &e),
            }
        } else {
            HttpResponse::error(404, "NOT_FOUND", "knowledge base not found")
        }
    }

    pub(crate) async fn handle_list_knowledge_documents(
        &self,
        req: &HttpRequest,
        kb_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Some(ref pg) = self.pg {
            let uid = match parse_pg_uid(&principal.user_id) {
                Ok(u) => u,
                Err(resp) => return resp,
            };
            match knowledge_pg::list_documents(pg, uid, kb_id).await {
                Ok(docs) => {
                    let rows: Vec<String> = docs.iter().map(doc_dto_json).collect();
                    HttpResponse::json(200, format!("[{}]", rows.join(",")))
                }
                Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
            }
        } else {
            HttpResponse::json(200, "[]".to_string())
        }
    }

    pub(crate) async fn handle_delete_knowledge_document(
        &self,
        req: &HttpRequest,
        kb_id: &str,
        doc_id: &str,
    ) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        if let Some(ref pg) = self.pg {
            let uid = match parse_pg_uid(&principal.user_id) {
                Ok(u) => u,
                Err(resp) => return resp,
            };
            let target_doc = knowledge_pg::list_documents(pg, uid, kb_id)
                .await
                .unwrap_or_default()
                .into_iter()
                .find(|d| d.id == doc_id);
            if let Some(ref d) = target_doc {
                if let Err(msg) = ensure_document_deletable(&d.status) {
                    return HttpResponse::error(409, "DOCUMENT_PROCESSING", msg);
                }
            }
            let storage_path = target_doc
                .map(|d| d.storage_path)
                .filter(|s| !s.trim().is_empty());
            let event_key = format!("cleanup:doc:{}", doc_id);
            let cleanup_json = self.build_resource_cleanup_payload_json(
                &event_key,
                storage_path.into_iter().collect(),
                Some(doc_id.to_string()),
                Some(kb_id.to_string()),
            );
            match knowledge_pg::delete_document_with_outbox(
                pg,
                uid,
                kb_id,
                doc_id,
                Some((
                    &event_key,
                    crate::infra::rabbitmq_worker::QUEUE_RESOURCE_CLEANUP,
                    &cleanup_json,
                )),
            )
            .await
            {
                Ok(true) => HttpResponse::json(200, r#"{"deleted":true}"#.to_string()),
                Ok(false) => HttpResponse::error(404, "NOT_FOUND", "document not found"),
                Err(e) => HttpResponse::error(500, "DOC_DELETE_FAILED", &e),
            }
        } else {
            HttpResponse::error(404, "NOT_FOUND", "document not found")
        }
    }

    pub(crate) async fn handle_get_knowledge_settings(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let pubkey_opt = match parse_client_pubkey_header(req.header("x-client-pubkey")) {
            Ok(pk) => pk,
            Err(e) => return HttpResponse::error(400, "INVALID_CLIENT_PUBKEY", &e.to_string()),
        };
        if let Some(ref pg) = self.pg {
            let uid = match parse_pg_uid(&principal.user_id) {
                Ok(u) => u,
                Err(resp) => return resp,
            };
            match knowledge_pg::get_user_settings(pg, uid).await {
                Ok(settings) => {
                    let sealed = match (
                        pubkey_opt.as_ref(),
                        knowledge_pg::decrypt_mineru_token(self.auth.cipher().as_ref(), &settings),
                    ) {
                        (Some(pk), Ok(Some(plain))) => {
                            match wrap_optional_secret(self.auth.cipher().as_ref(), Some(pk), &plain) {
                                Ok(v) => v,
                                Err(err) => {
                                    eprintln!("[knowledge-settings] SEC-02 wrap failed for uid={uid}: {err}");
                                    None
                                }
                            }
                        }
                        (Some(_), Err(err)) => {
                            eprintln!("[knowledge-settings] SEC-01 decrypt failed for uid={uid}: {err}");
                            None
                        }
                        _ => None,
                    };
                    HttpResponse::json(
                        200,
                        format_knowledge_settings_json(
                            settings.has_mineru_token,
                            sealed.as_deref(),
                            settings.updated_at,
                        ),
                    )
                }
                Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
            }
        } else {
            HttpResponse::json(
                200,
                r#"{"has_mineru_token":false,"mineru_token":null,"updated_at":null}"#.to_string(),
            )
        }
    }

    pub(crate) async fn handle_update_knowledge_settings(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let update_action = resolve_settings_token_update(&json);
        if let Some(ref pg) = self.pg {
            let uid = match parse_pg_uid(&principal.user_id) {
                Ok(u) => u,
                Err(resp) => return resp,
            };
            let settings_res = match &update_action {
                SettingsTokenUpdate::Keep => knowledge_pg::get_user_settings(pg, uid).await,
                SettingsTokenUpdate::Clear => {
                    knowledge_pg::upsert_user_settings(pg, self.auth.cipher().as_ref(), uid, None)
                        .await
                }
                SettingsTokenUpdate::Set(tok) => {
                    knowledge_pg::upsert_user_settings(
                        pg,
                        self.auth.cipher().as_ref(),
                        uid,
                        Some(tok.as_str()),
                    )
                    .await
                }
            };
            match settings_res {
                Ok(settings) => {
                    HttpResponse::json(
                        200,
                        format_knowledge_settings_json(
                            settings.has_mineru_token,
                            None,
                            settings.updated_at,
                        ),
                    )
                }
                Err(e) => HttpResponse::error(400, "SETTINGS_UPDATE_FAILED", &e),
            }
        } else {
            HttpResponse::json(
                200,
                format_knowledge_settings_json(
                    matches!(update_action, SettingsTokenUpdate::Set(_)),
                    None,
                    0,
                ),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ensure_document_deletable_blocks_processing_and_allows_terminal_states() {
        assert!(ensure_document_deletable("processing").is_err());
        assert!(ensure_document_deletable("PROCESSING").is_err());
        assert!(ensure_document_deletable("uploaded").is_ok());
        assert!(ensure_document_deletable("ready").is_ok());
        assert!(ensure_document_deletable("failed").is_ok());
    }

    #[test]
    fn format_knowledge_settings_json_handles_sealed_token_and_zero_timestamp() {
        let empty = format_knowledge_settings_json(false, None, 0);
        assert_eq!(
            empty,
            r#"{"has_mineru_token":false,"mineru_token":null,"updated_at":null}"#
        );

        let sealed = format_knowledge_settings_json(true, Some("enc:v1:abc"), 1_700_000_000);
        assert!(sealed.contains(r#""has_mineru_token":true"#));
        assert!(sealed.contains(r#""mineru_token":"enc:v1:abc""#));
        assert!(sealed.contains(r#""updated_at":"2023-"#));
    }
}
