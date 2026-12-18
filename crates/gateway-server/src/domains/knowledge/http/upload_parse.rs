//! Pure multipart parsing, upload validation, `varchar(30)`-safe `file_type` normalization,
//! MinIO object-key generation, ingest state-machine validation, and chunking recommendation.

use std::collections::BTreeMap;

use crate::infra::rabbitmq_worker::KnowledgeChunkingParams;
use crate::json::JsonValue;

pub(crate) const MAX_KNOWLEDGE_UPLOAD_BYTES: usize = 50 * 1024 * 1024;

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
            break;
        }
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

        let (header_end, body_start) =
            if let Some(off) = find_subslice(&body[pos..], b"\r\n\r\n") {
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

pub(crate) fn infer_mime_from_filename(file_name: &str) -> &'static str {
    let lower = file_name.trim().to_ascii_lowercase();
    if lower.ends_with(".pdf") {
        "application/pdf"
    } else if lower.ends_with(".docx") {
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
    } else if lower.ends_with(".pptx") {
        "application/vnd.openxmlformats-officedocument.presentationml.presentation"
    } else if lower.ends_with(".xlsx") {
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    } else if lower.ends_with(".doc") {
        "application/msword"
    } else if lower.ends_with(".ppt") {
        "application/vnd.ms-powerpoint"
    } else if lower.ends_with(".md") || lower.ends_with(".markdown") {
        "text/markdown"
    } else if lower.ends_with(".json") {
        "application/json"
    } else if lower.ends_with(".csv") {
        "text/csv"
    } else if lower.ends_with(".txt") {
        "text/plain"
    } else if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else {
        "application/octet-stream"
    }
}

/// Normalizes an HTTP MIME type or extension into a canonical short document type
/// guaranteed to be non-empty and `<= 30` characters (`knowledge.documents.file_type varchar(30)`).
pub(crate) fn normalize_document_file_type(raw_mime_or_type: &str, file_name: &str) -> String {
    let name_l = file_name.trim().to_ascii_lowercase();
    let mime_l = raw_mime_or_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    if name_l.ends_with(".docx") || mime_l.contains("wordprocessingml") || mime_l == "docx" {
        return "docx".to_string();
    }
    if name_l.ends_with(".pptx") || mime_l.contains("presentationml") || mime_l == "pptx" {
        return "pptx".to_string();
    }
    if name_l.ends_with(".xlsx") || mime_l.contains("spreadsheetml") || mime_l == "xlsx" {
        return "xlsx".to_string();
    }
    if name_l.ends_with(".doc") || mime_l.contains("msword") || mime_l == "doc" {
        return "doc".to_string();
    }
    if name_l.ends_with(".ppt") || mime_l.contains("ms-powerpoint") || mime_l == "ppt" {
        return "ppt".to_string();
    }
    if name_l.ends_with(".pdf") || mime_l == "application/pdf" || mime_l == "pdf" {
        return "pdf".to_string();
    }
    if name_l.ends_with(".md")
        || name_l.ends_with(".markdown")
        || mime_l == "text/markdown"
        || mime_l == "markdown"
        || mime_l == "md"
    {
        return "markdown".to_string();
    }
    if name_l.ends_with(".csv") || mime_l == "text/csv" || mime_l == "csv" {
        return "csv".to_string();
    }
    if name_l.ends_with(".json") || mime_l == "application/json" || mime_l == "json" {
        return "json".to_string();
    }
    if name_l.ends_with(".txt") || mime_l == "text/plain" || mime_l == "txt" {
        return "txt".to_string();
    }
    if name_l.ends_with(".png") || mime_l == "image/png" || mime_l == "png" {
        return "png".to_string();
    }
    if name_l.ends_with(".jpg")
        || name_l.ends_with(".jpeg")
        || mime_l == "image/jpeg"
        || mime_l == "jpg"
        || mime_l == "jpeg"
    {
        return "jpg".to_string();
    }

    let candidate = if !mime_l.is_empty() && mime_l.chars().count() <= 30 {
        mime_l
    } else if let Some((_, sub)) = mime_l.split_once('/') {
        sub.chars().take(30).collect()
    } else {
        mime_l.chars().take(30).collect()
    };
    if candidate.is_empty() {
        "bin".to_string()
    } else {
        candidate
    }
}

/// Validates uploaded document byte length against empty-file (422) and max-size (413) limits.
pub(crate) fn validate_upload_bytes(
    bytes: &[u8],
) -> Result<(), (u16, &'static str, &'static str)> {
    if bytes.is_empty() {
        return Err((422, "EMPTY_DOCUMENT", "上传的文档内容不能为空"));
    }
    if bytes.len() > MAX_KNOWLEDGE_UPLOAD_BYTES {
        return Err((413, "FILE_TOO_LARGE", "上传文档体积不能超过 50 MB"));
    }
    Ok(())
}

/// Builds a collision-resistant MinIO object key scoped strictly under `kb/{user_id}/{kb_id}/`.
pub(crate) fn build_knowledge_object_key(
    user_id: i64,
    kb_id: &str,
    file_name: &str,
    ts_secs: u64,
    seq: u64,
) -> String {
    let safe_name: String = file_name
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(120)
        .collect();
    let final_name = if safe_name.trim_matches('_').is_empty() {
        format!("document{safe_name}")
    } else {
        safe_name
    };
    format!("kb/{}/{}/{}_{}_{}", user_id, kb_id.trim(), ts_secs, seq, final_name)
}

/// Enforces the strict two-step document status transition:
/// - Confirm ingest (`/document-ingest`): only allowed from `uploaded`
/// - Retry ingest (`/document-retry`): only allowed from `failed`
/// - Rejects `processing` (`409 INGESTION_ALREADY_ACTIVE`) and `ready` (`409 DOCUMENT_ALREADY_READY`).
pub(crate) fn validate_ingest_transition(
    current_status: &str,
    is_retry: bool,
) -> Result<(), (u16, &'static str, &'static str)> {
    match (current_status.trim(), is_retry) {
        ("processing", _) => Err((
            409,
            "INGESTION_ALREADY_ACTIVE",
            "文档正在入库处理中，请勿重复提交",
        )),
        ("ready", _) => Err((
            409,
            "DOCUMENT_ALREADY_READY",
            "文档已入库就绪，无需重复入库",
        )),
        ("uploaded", false) => Ok(()),
        ("failed", true) => Ok(()),
        ("failed", false) => Err((
            409,
            "DOCUMENT_NOT_UPLOADED",
            "入库失败的文档请使用重试入库接口",
        )),
        ("uploaded", true) => Err((
            409,
            "DOCUMENT_NOT_FAILED",
            "待入库文档请使用确认入库接口",
        )),
        _ => Err((409, "INVALID_DOC_STATUS", "当前文档状态不支持入库")),
    }
}

/// Extracts effective [`KnowledgeChunkingParams`] from an explicit request `chunking` object,
/// falling back to the knowledge base's stored `config` JSON and then canonical defaults.
pub(crate) fn resolve_effective_chunking(
    req_chunking: Option<&JsonValue>,
    kb_config: Option<&JsonValue>,
) -> KnowledgeChunkingParams {
    let pick_str = |key: &str| {
        req_chunking
            .and_then(|v| v.get_str(key))
            .or_else(|| kb_config.and_then(|v| v.get_str(key)))
    };
    let pick_u64 = |key: &str| {
        req_chunking
            .and_then(|v| v.get_u64(key))
            .or_else(|| kb_config.and_then(|v| v.get_u64(key)))
    };
    let strategy = match pick_str("chunk_strategy") {
        Some("recursive_character") => "recursive_character".to_string(),
        _ => "parent_child_markdown".to_string(),
    };
    let size = (pick_u64("child_chunk_size").unwrap_or(500) as usize).clamp(128, 2000);
    let max_overlap = size.saturating_sub(1).min(500);
    let overlap = (pick_u64("child_chunk_overlap").unwrap_or(80) as usize).min(max_overlap);
    KnowledgeChunkingParams {
        chunk_strategy: strategy,
        child_chunk_size: size,
        child_chunk_overlap: overlap,
    }
}

/// Recommends a chunking strategy based on real document text sample, file type, and size.
pub(crate) fn recommend_chunking_from_sample(
    sample_text: &str,
    file_type: &str,
    size_bytes: i64,
) -> (&'static str, u64, u64, String) {
    let mut strategy = "parent_child_markdown";
    let mut size = 500u64;
    let mut overlap = 80u64;
    let mut reason = "结构化文档推荐使用 Markdown 父子分段，保留章节层级上下文。".to_string();

    let lines: Vec<&str> = sample_text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect();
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
    let ft = file_type.to_ascii_lowercase();
    if !lines.is_empty() && heading_lines >= 2 {
        strategy = "parent_child_markdown";
        size = if avg_line_chars > 120 || size_bytes > 1024 * 1024 {
            640
        } else {
            512
        };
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
    } else if size_bytes > 2 * 1024 * 1024 {
        size = 640;
        overlap = 100;
        reason = format!(
            "文档体积 {:.1} MB，推荐增大子块长度减少碎片并保持语义连贯。",
            size_bytes as f64 / (1024.0 * 1024.0)
        );
    }
    (strategy, size, overlap, reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recommend_chunk_params_handles_markdown_csv_and_large_binary() {
        let md = "# 一级\n内容段落\n## 二级\n更多说明\n";
        let (s1, sz1, ov1, _) = recommend_chunking_from_sample(md, "markdown", md.len() as i64);
        assert_eq!(s1, "parent_child_markdown");
        assert_eq!(sz1, 512);
        assert_eq!(ov1, 80);

        let csv = "a,b,c,d\n1,2,3,4\n5,6,7,8\n";
        let (s2, sz2, ov2, _) = recommend_chunking_from_sample(csv, "csv", csv.len() as i64);
        assert_eq!(s2, "recursive_character");
        assert_eq!(sz2, 384);
        assert_eq!(ov2, 60);

        let (s3, sz3, ov3, _) = recommend_chunking_from_sample("", "pdf", 3 * 1024 * 1024);
        assert_eq!(s3, "parent_child_markdown");
        assert_eq!(sz3, 640);
        assert_eq!(ov3, 100);
    }

    #[test]
    fn normalize_document_file_type_bounds_long_office_mimes_within_varchar_30() {
        let docx = normalize_document_file_type(
            "report.docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        );
        assert_eq!(docx, "docx");
        assert!(docx.len() <= 30);

        assert!(validate_upload_bytes(&[]).is_err());
        assert!(validate_upload_bytes(&[1u8; 16]).is_ok());
    }
}
