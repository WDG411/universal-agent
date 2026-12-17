//! Knowledge document upload (`multipart/form-data` binary-safe + JSON compatibility),
//! ingest/retry dispatch, and chunking recommendation handlers.

use std::collections::BTreeMap;

use crate::http::{GatewayApp, HttpRequest, HttpResponse};
use crate::http_aligned::{parse_pg_uid, serialize_json_value};
use crate::json::{json_string, parse_json};
use crate::modules::knowledge_pg;

use super::aligned_doc_dto_json;

/// Parsed result of a `multipart/form-data` upload payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedMultipartUpload {
    pub fields: BTreeMap<String, String>,
    pub file_bytes: Vec<u8>,
    pub file_name: Option<String>,
    pub content_type: Option<String>,
}

/// Extract the RFC 2046 `boundary` parameter from a `Content-Type: multipart/form-data; ...` header.
pub(crate) fn extract_multipart_boundary(content_type: &str) -> Option<String> {
    let lower = content_type.to_ascii_lowercase();
    if !lower.contains("multipart/form-data") {
        return None;
    }
    for param in content_type.split(';').skip(1) {
        let trimmed = param.trim();
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        if k.trim().eq_ignore_ascii_case("boundary") {
            let unquoted = v.trim().trim_matches('"').trim();
            if !unquoted.is_empty() {
                return Some(unquoted.to_string());
            }
        }
    }
    None
}

/// Parse an RFC 2046 `multipart/form-data` byte stream without UTF-8 lossy conversion on file bytes.
pub(crate) fn parse_multipart_form_data(
    body: &[u8],
    boundary: &str,
) -> Result<ParsedMultipartUpload, String> {
    if boundary.is_empty() {
        return Err("empty multipart boundary".to_string());
    }
    let delim = format!("--{}", boundary).into_bytes();
    let mut pos = find_subslice(body, &delim)
        .ok_or_else(|| "multipart boundary not found in request body".to_string())?;

    let mut fields = BTreeMap::new();
    let mut file_bytes: Option<Vec<u8>> = None;
    let mut file_name: Option<String> = None;
    let mut content_type: Option<String> = None;

    loop {
        pos += delim.len();
        if body.get(pos..pos + 2) == Some(b"--") {
            break; // closing boundary `--<boundary>--`
        }
        // Skip optional transport padding & CRLF/LF after boundary
        while matches!(body.get(pos), Some(b' ' | b'\t')) {
            pos += 1;
        }
        if body.get(pos..pos + 2) == Some(b"\r\n") {
            pos += 2;
        } else if body.get(pos) == Some(&b'\n') {
            pos += 1;
        } else if pos >= body.len() {
            break;
        }

        // Locate header/body separator
        let (header_end, body_start) = if let Some(off) = find_subslice(&body[pos..], b"\r\n\r\n") {
            (pos + off, pos + off + 4)
        } else if let Some(off) = find_subslice(&body[pos..], b"\n\n") {
            (pos + off, pos + off + 2)
        } else {
            return Err("malformed multipart part: missing header separator".to_string());
        };

        let header_str = String::from_utf8_lossy(&body[pos..header_end]);
        let mut part_name: Option<String> = None;
        let mut part_filename: Option<String> = None;
        let mut part_ct: Option<String> = None;

        for line in header_str.lines() {
            let Some((hname, hval)) = line.split_once(':') else {
                continue;
            };
            let hname_l = hname.trim().to_ascii_lowercase();
            let hval_t = hval.trim();
            if hname_l == "content-disposition" {
                for param in hval_t.split(';').skip(1) {
                    let p = param.trim();
                    let Some((pk, pv)) = p.split_once('=') else {
                        continue;
                    };
                    let pk_l = pk.trim().to_ascii_lowercase();
                    let pv_clean = pv.trim().trim_matches('"').to_string();
                    if pk_l == "name" {
                        part_name = Some(pv_clean);
                    } else if pk_l == "filename" && part_filename.is_none() {
                        part_filename = Some(pv_clean);
                    } else if pk_l == "filename*" {
                        if let Some(decoded) = decode_rfc5987_filename(&pv_clean) {
                            part_filename = Some(decoded);
                        }
                    }
                }
            } else if hname_l == "content-type" && !hval_t.is_empty() {
                part_ct = Some(hval_t.to_string());
            }
        }

        // Find next boundary preceded by CRLF or LF (CRLF belongs to boundary delimiter per RFC 2046)
        let crlf_delim = [b"\r\n".as_slice(), delim.as_slice()].concat();
        let lf_delim = [b"\n".as_slice(), delim.as_slice()].concat();
        let (part_end, next_delim_pos) =
            if let Some(off) = find_subslice(&body[body_start..], &crlf_delim) {
                (body_start + off, body_start + off + 2)
            } else if let Some(off) = find_subslice(&body[body_start..], &lf_delim) {
                (body_start + off, body_start + off + 1)
            } else if let Some(off) = find_subslice(&body[body_start..], &delim) {
                (body_start + off, body_start + off)
            } else {
                return Err("malformed multipart body: missing closing boundary".to_string());
            };

        let raw_part = &body[body_start..part_end];
        let is_file_part = part_name.as_deref() == Some("file")
            || (part_filename.is_some() && file_bytes.is_none());

        if is_file_part {
            file_bytes = Some(raw_part.to_vec());
            if let Some(fname) = part_filename.filter(|s| !s.trim().is_empty()) {
                file_name = Some(fname);
            }
            if let Some(ct) = part_ct.filter(|s| !s.trim().is_empty()) {
                content_type = Some(ct);
            }
        } else if let Some(name) = part_name {
            let val = String::from_utf8_lossy(raw_part).trim().to_string();
            fields.insert(name, val);
        }

        pos = next_delim_pos;
    }

    Ok(ParsedMultipartUpload {
        fields,
        file_bytes: file_bytes.unwrap_or_default(),
        file_name,
        content_type,
    })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn decode_rfc5987_filename(raw: &str) -> Option<String> {
    let encoded = raw
        .strip_prefix("UTF-8''")
        .or_else(|| raw.strip_prefix("utf-8''"))?;
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok().filter(|s| !s.trim().is_empty())
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn infer_mime_from_filename(file_name: &str) -> &'static str {
    let lower = file_name.to_ascii_lowercase();
    if lower.ends_with(".pdf") {
        "application/pdf"
    } else if lower.ends_with(".docx") {
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
    } else if lower.ends_with(".pptx") {
        "application/vnd.openxmlformats-officedocument.presentationml.presentation"
    } else if lower.ends_with(".md") {
        "text/markdown"
    } else if lower.ends_with(".json") {
        "application/json"
    } else if lower.ends_with(".csv") {
        "text/csv"
    } else if lower.ends_with(".txt") {
        "text/plain"
    } else {
        "application/octet-stream"
    }
}

impl GatewayApp {
    pub(crate) async fn handle_knowledge_doc_upload(&self, req: &HttpRequest) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };

        let (kb_id, file_name, file_type, embedding_model, raw_bytes): (
            String,
            String,
            String,
            String,
            Vec<u8>,
        ) = if let Some(ct_header) = req
            .header("content-type")
            .filter(|v| v.to_ascii_lowercase().contains("multipart/form-data"))
        {
            let boundary = match extract_multipart_boundary(ct_header) {
                Some(b) => b,
                None => {
                    return HttpResponse::error(
                        400,
                        "INVALID_MULTIPART",
                        "multipart/form-data missing boundary parameter",
                    )
                }
            };
            let parsed = match parse_multipart_form_data(req.body_bytes(), &boundary) {
                Ok(p) => p,
                Err(e) => return HttpResponse::error(400, "INVALID_MULTIPART", &e),
            };
            let kb_id = parsed
                .fields
                .get("kb_id")
                .or_else(|| parsed.fields.get("knowledge_base_id"))
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            let file_name = parsed
                .fields
                .get("file_name")
                .or_else(|| parsed.fields.get("filename"))
                .filter(|s| !s.trim().is_empty())
                .cloned()
                .or(parsed.file_name)
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            let file_type = parsed
                .fields
                .get("file_type")
                .or_else(|| parsed.fields.get("mime_type"))
                .filter(|s| !s.trim().is_empty())
                .cloned()
                .or(parsed.content_type)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| infer_mime_from_filename(&file_name).to_string());
            let embedding_model = parsed
                .fields
                .get("embedding_model")
                .filter(|s| !s.trim().is_empty())
                .cloned()
                .unwrap_or_else(|| "text-embedding-v3".to_string());
            (kb_id, file_name, file_type, embedding_model, parsed.file_bytes)
        } else {
            let json = match parse_json(&req.body) {
                Ok(v) => v,
                Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
            };
            let kb_id = json
                .get_str("kb_id")
                .or_else(|| json.get_str("knowledge_base_id"))
                .unwrap_or("")
                .trim()
                .to_string();
            let file_name = json
                .get_str("file_name")
                .or_else(|| json.get_str("filename"))
                .unwrap_or("")
                .trim()
                .to_string();
            let content = json.get_str("content").unwrap_or("");
            let file_type = json
                .get_str("file_type")
                .or_else(|| json.get_str("mime_type"))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("text/plain")
                .to_string();
            let embedding_model = json
                .get_str("embedding_model")
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("text-embedding-v3")
                .to_string();
            (
                kb_id,
                file_name,
                file_type,
                embedding_model,
                content.as_bytes().to_vec(),
            )
        };

        if kb_id.is_empty() || file_name.is_empty() {
            return HttpResponse::error(400, "INVALID_DOC", "kb_id and file_name are required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let safe_name: String = file_name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let object_key = format!(
            "kb/{}/{}/{}_{}",
            uid,
            kb_id,
            crate::crypto::unix_now_secs(),
            safe_name
        );
        if let Some(ref minio) = self.minio_s3 {
            let bucket = &self.config.minio_knowledge_bucket;
            if let Err(err) = minio.ensure_bucket(bucket).await {
                return HttpResponse::error(502, "MINIO_BUCKET_ERROR", &err);
            }
            if let Err(err) = minio
                .put_object(bucket, &object_key, &file_type, &raw_bytes)
                .await
            {
                return HttpResponse::error(502, "MINIO_UPLOAD_ERROR", &err);
            }
        }
        let doc = match knowledge_pg::create_document(
            pg,
            uid,
            &kb_id,
            &file_name,
            &file_type,
            raw_bytes.len() as i64,
            &object_key,
        )
        .await
        {
            Ok(d) => d,
            Err(e) => return HttpResponse::error(400, "DOC_CREATE_FAILED", &e),
        };
        let _ = knowledge_pg::enqueue_ingestion_job(
            pg,
            uid,
            &doc.id,
            &embedding_model,
            "{}",
            false,
            None,
        )
        .await;
        self.enqueue_knowledge_ingest_outbox(uid, &doc, &embedding_model)
            .await;
        crate::domains::console::http::inc_daily_metric(pg, "documents_uploaded", 1).await;
        HttpResponse::json(201, aligned_doc_dto_json(&doc))
    }

    pub(crate) async fn handle_knowledge_doc_ingest_or_retry(
        &self,
        req: &HttpRequest,
    ) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let doc_id = json.get_str("doc_id").unwrap_or("").trim();
        if doc_id.is_empty() {
            return HttpResponse::error(400, "INVALID_DOC", "doc_id is required");
        }
        let pg = match self.pg.as_ref() {
            Some(p) => p,
            None => return HttpResponse::error(503, "DB_REQUIRED", "PostgreSQL is required"),
        };
        let uid = match parse_pg_uid(&principal.user_id) {
            Ok(u) => u,
            Err(resp) => return resp,
        };
        let doc = match Self::fetch_owned_document(pg, uid, doc_id).await {
            Ok(Some(d)) => d,
            Ok(None) => return HttpResponse::error(404, "NOT_FOUND", "document not found"),
            Err(e) => return HttpResponse::error(500, "DB_ERROR", &e),
        };
        let embedding_model = json
            .get_str("embedding_model")
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("text-embedding-v3");
        let chunking_json = json
            .get("chunking")
            .map(serialize_json_value)
            .unwrap_or_else(|| "{}".to_string());
        if let Err(e) = knowledge_pg::enqueue_ingestion_job(
            pg,
            uid,
            &doc.id,
            embedding_model,
            &chunking_json,
            false,
            None,
        )
        .await
        {
            return HttpResponse::error(400, "INGEST_ENQUEUE_FAILED", &e);
        }
        self.enqueue_knowledge_ingest_outbox(uid, &doc, embedding_model)
            .await;
        match Self::fetch_owned_document(pg, uid, doc_id).await {
            Ok(Some(updated)) => HttpResponse::json(200, aligned_doc_dto_json(&updated)),
            Ok(None) => HttpResponse::error(404, "NOT_FOUND", "document not found"),
            Err(e) => HttpResponse::error(500, "DB_ERROR", &e),
        }
    }

    pub(crate) async fn handle_knowledge_recommend_chunking(
        &self,
        req: &HttpRequest,
    ) -> HttpResponse {
        let principal = match self.authenticate(req).await {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let json = match parse_json(&req.body) {
            Ok(v) => v,
            Err(e) => return HttpResponse::error(400, "INVALID_JSON", &e.to_string()),
        };
        let doc_id = json.get_str("doc_id").unwrap_or("").trim();
        let mut strategy = "parent_child_markdown";
        let mut size = 500u64;
        let mut overlap = 80u64;
        let mut reason = "结构化文档推荐使用 Markdown 父子分段，保留章节层级上下文。".to_string();
        if let (Some(ref pg), Ok(uid)) = (self.pg.as_ref(), parse_pg_uid(&principal.user_id)) {
            if let Ok(Some(doc)) = Self::fetch_owned_document(pg, uid, doc_id).await {
                let mut sample_text = String::new();
                if let Some(ref minio) = self.minio_s3 {
                    if let Ok(bytes) = minio
                        .get_object(&self.config.minio_knowledge_bucket, &doc.storage_path)
                        .await
                    {
                        let sample_slice = &bytes[..bytes.len().min(32_768)];
                        if !sample_slice.contains(&0) {
                            sample_text.push_str(&String::from_utf8_lossy(sample_slice));
                        }
                    }
                }
                if sample_text.is_empty() {
                    if let Ok(rows) = pg
                        .query_params(
                            "SELECT content FROM knowledge.parent_chunks WHERE doc_id = $1::uuid ORDER BY chunk_index ASC LIMIT 8",
                            &[&doc.id],
                        )
                        .await
                    {
                        for r in rows {
                            sample_text.push_str(&r.get_str("content"));
                            sample_text.push('\n');
                        }
                    }
                }
                let lines: Vec<&str> = sample_text.lines().filter(|l| !l.trim().is_empty()).collect();
                let heading_lines = lines
                    .iter()
                    .filter(|l| l.trim_start().starts_with('#'))
                    .count();
                let table_or_csv_lines = lines
                    .iter()
                    .filter(|l| l.contains('|') || l.matches(',').count() >= 3)
                    .count();
                let avg_line_chars = if lines.is_empty() {
                    0usize
                } else {
                    lines.iter().map(|l| l.chars().count()).sum::<usize>() / lines.len()
                };
                let ft = doc.file_type.to_ascii_lowercase();
                if !lines.is_empty() && heading_lines >= 2 {
                    strategy = "parent_child_markdown";
                    size = if avg_line_chars > 120 || doc.size_bytes > 1024 * 1024 { 640 } else { 512 };
                    overlap = if size >= 640 { 96 } else { 80 };
                    reason = format!(
                        "检测到 {} 个 Markdown 标题行（平均行长 {} 字），推荐使用父子分段保留章节结构。",
                        heading_lines, avg_line_chars
                    );
                } else if (!lines.is_empty() && table_or_csv_lines * 3 >= lines.len())
                    || ft.contains("csv")
                    || ft.contains("txt")
                    || ft.contains("plain")
                {
                    strategy = "recursive_character";
                    size = if avg_line_chars > 140 { 480 } else { 384 };
                    overlap = 60;
                    reason = format!(
                        "检测到无明显标题层级的纯文本/表格特征（样本 {} 行，平均 {} 字），推荐递归字符均匀切分。",
                        lines.len(),
                        avg_line_chars
                    );
                } else if doc.size_bytes > 2 * 1024 * 1024 {
                    size = 640;
                    overlap = 100;
                    reason = format!(
                        "文档体积 {:.1} MB，推荐增大子块长度减少碎片并保持语义连贯。",
                        doc.size_bytes as f64 / (1024.0 * 1024.0)
                    );
                }
            }
        }
        HttpResponse::json(
            200,
            format!(
                r#"{{"chunking":{{"chunk_strategy":{},"child_chunk_size":{},"child_chunk_overlap":{}}},"reason":{}}}"#,
                json_string(strategy),
                size,
                overlap,
                json_string(&reason),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_multipart_body(boundary: &str, fields: &[(&str, &str)], file: (&str, &str, &[u8])) -> Vec<u8> {
        let mut out = Vec::new();
        for (k, v) in fields {
            out.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
            out.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{}\"\r\n\r\n", k).as_bytes(),
            );
            out.extend_from_slice(v.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
        out.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
                file.0, file.1
            )
            .as_bytes(),
        );
        out.extend_from_slice(file.2);
        out.extend_from_slice(format!("\r\n--{}--\r\n", boundary).as_bytes());
        out
    }

    #[test]
    fn test_multipart_lossless_binary_pdf_extraction() {
        let boundary = "----GatewayBoundaryPdf9876";
        let ct = format!("multipart/form-data; boundary=\"{}\"", boundary);
        assert_eq!(
            extract_multipart_boundary(&ct).as_deref(),
            Some(boundary)
        );

        // Realistic PDF header with invalid UTF-8 binary bytes, NULs, and embedded CRLF
        let pdf_bytes: Vec<u8> = vec![
            b'%', b'P', b'D', b'F', b'-', b'1', b'.', b'7', b'\n',
            b'%', 0xE2, 0xE3, 0xCF, 0xD3, b'\r', b'\n',
            0x00, 0xFF, 0xFE, 0x80, 0x81, b'e', b'n', b'd', b'o', b'b', b'j',
        ];
        let body = build_multipart_body(
            boundary,
            &[("kb_id", "kb-100"), ("embedding_model", "text-embedding-v4")],
            ("spec.pdf", "application/pdf", &pdf_bytes),
        );

        let parsed = parse_multipart_form_data(&body, boundary).expect("parse pdf multipart");
        assert_eq!(parsed.fields.get("kb_id").map(String::as_str), Some("kb-100"));
        assert_eq!(
            parsed.fields.get("embedding_model").map(String::as_str),
            Some("text-embedding-v4")
        );
        assert_eq!(parsed.file_name.as_deref(), Some("spec.pdf"));
        assert_eq!(parsed.content_type.as_deref(), Some("application/pdf"));
        assert_eq!(parsed.file_bytes, pdf_bytes);
    }

    #[test]
    fn test_multipart_lossless_binary_docx_extraction() {
        let boundary = "WebKitFormBoundaryDocx42";
        let docx_bytes: Vec<u8> = vec![
            b'P', b'K', 0x03, 0x04, 0x14, 0x00, 0x06, 0x00, 0x08, 0x00, 0x00, 0x00,
            0xFF, 0xD8, 0xA0, 0xC1, b'\n', 0x00, 0x7F, 0x99,
        ];
        let body = build_multipart_body(
            boundary,
            &[
                ("knowledge_base_id", "kb-202"),
                ("file_name", "architecture.docx"),
            ],
            (
                "raw.docx",
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                &docx_bytes,
            ),
        );

        let parsed = parse_multipart_form_data(&body, boundary).expect("parse docx multipart");
        assert_eq!(
            parsed.fields.get("knowledge_base_id").map(String::as_str),
            Some("kb-202")
        );
        assert_eq!(
            parsed.fields.get("file_name").map(String::as_str),
            Some("architecture.docx")
        );
        assert_eq!(parsed.file_bytes, docx_bytes);
    }
}
