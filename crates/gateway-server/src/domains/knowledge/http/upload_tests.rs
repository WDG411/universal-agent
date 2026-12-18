use super::upload_parse::*;
use crate::json::parse_json;

fn build_multipart_body(
    boundary: &str,
    fields: &[(&str, &str)],
    file: (&str, &str, &[u8]),
) -> Vec<u8> {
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
fn multipart_preserves_lossless_binary_pdf_and_docx_bytes() {
    let boundary = "----GatewayBoundaryPdf9876";
    let ct = format!("multipart/form-data; boundary=\"{}\"", boundary);
    assert_eq!(extract_multipart_boundary(&ct).as_deref(), Some(boundary));
    assert_eq!(extract_multipart_boundary("application/json"), None);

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
    assert_eq!(parsed.file_name.as_deref(), Some("spec.pdf"));
    assert_eq!(parsed.content_type.as_deref(), Some("application/pdf"));
    assert_eq!(parsed.file_bytes, pdf_bytes);

    let docx_bytes: Vec<u8> = vec![b'P', b'K', 0x03, 0x04, 0x14, 0x00, 0x00, 0xFF, 0x80];
    let body2 = build_multipart_body(
        "WebKitFormBoundaryDocx42",
        &[("knowledge_base_id", "kb-202"), ("file_name", "architecture.docx")],
        (
            "raw.docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            &docx_bytes,
        ),
    );
    let parsed2 = parse_multipart_form_data(&body2, "WebKitFormBoundaryDocx42").expect("parse docx");
    assert_eq!(parsed2.file_bytes, docx_bytes);
    assert!(parse_multipart_form_data(b"not-a-multipart", "missing").is_err());
}

#[test]
fn normalize_document_file_type_always_fits_varchar_30_including_office_mimes() {
    let cases = [
        (
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "方案.docx",
            "docx",
        ),
        (
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            "汇报.pptx",
            "pptx",
        ),
        (
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "统计.xlsx",
            "xlsx",
        ),
        ("application/pdf; charset=binary", "手册.pdf", "pdf"),
        ("text/markdown", "README.md", "markdown"),
        ("text/plain", "notes.txt", "txt"),
        ("text/csv", "data.csv", "csv"),
        ("image/png", "diagram.png", "png"),
        ("image/jpeg", "photo.jpeg", "jpg"),
    ];
    for (mime, fname, expected) in cases {
        let got = normalize_document_file_type(mime, fname);
        assert_eq!(got, expected, "mime={mime}, fname={fname}");
        assert!(got.chars().count() <= 30);
    }
    let long_unknown = normalize_document_file_type(
        "application/vnd.super-long-proprietary-vendor-document-format-v2026",
        "archive.custom",
    );
    assert!(!long_unknown.is_empty());
    assert!(long_unknown.chars().count() <= 30);
    assert_eq!(normalize_document_file_type("", ""), "bin");
}

#[test]
fn validate_upload_bytes_rejects_empty_422_and_oversized_413() {
    let empty_err = validate_upload_bytes(&[]).unwrap_err();
    assert_eq!(empty_err.0, 422);
    assert_eq!(empty_err.1, "EMPTY_DOCUMENT");

    assert!(validate_upload_bytes(b"hello").is_ok());

    let oversized = vec![0u8; MAX_KNOWLEDGE_UPLOAD_BYTES + 1];
    let big_err = validate_upload_bytes(&oversized).unwrap_err();
    assert_eq!(big_err.0, 413);
    assert_eq!(big_err.1, "FILE_TOO_LARGE");
}

#[test]
fn build_knowledge_object_key_scopes_under_user_and_kb_without_same_second_collision() {
    let k1 = build_knowledge_object_key(42, "kb-9", "技术方案.pdf", 1_700_000_000, 1);
    let k2 = build_knowledge_object_key(42, "kb-9", "接口规范.pdf", 1_700_000_000, 2);
    assert!(k1.starts_with("kb/42/kb-9/1700000000_1_"));
    assert!(k2.starts_with("kb/42/kb-9/1700000000_2_"));
    assert!(k1.ends_with(".pdf"));
    assert_ne!(k1, k2);
}

#[test]
fn validate_ingest_transition_enforces_strict_two_step_and_retry_state_machine() {
    // Confirm ingest only allowed from `uploaded`
    assert!(validate_ingest_transition("uploaded", false).is_ok());
    assert_eq!(validate_ingest_transition("processing", false).unwrap_err().0, 409);
    assert_eq!(validate_ingest_transition("processing", false).unwrap_err().1, "INGESTION_ALREADY_ACTIVE");
    assert_eq!(validate_ingest_transition("ready", false).unwrap_err().0, 409);
    assert_eq!(validate_ingest_transition("ready", false).unwrap_err().1, "DOCUMENT_ALREADY_READY");
    assert_eq!(validate_ingest_transition("failed", false).unwrap_err().1, "DOCUMENT_NOT_UPLOADED");

    // Retry only allowed from `failed`
    assert!(validate_ingest_transition("failed", true).is_ok());
    assert_eq!(validate_ingest_transition("uploaded", true).unwrap_err().1, "DOCUMENT_NOT_FAILED");
    assert_eq!(validate_ingest_transition("processing", true).unwrap_err().1, "INGESTION_ALREADY_ACTIVE");
    assert_eq!(validate_ingest_transition("ready", true).unwrap_err().1, "DOCUMENT_ALREADY_READY");
}

#[test]
fn resolve_effective_chunking_prefers_request_then_kb_config_then_defaults() {
    let kb_cfg = parse_json(
        r#"{"chunk_strategy":"recursive_character","child_chunk_size":384,"child_chunk_overlap":60}"#,
    )
    .unwrap();
    let req_cfg = parse_json(r#"{"child_chunk_size":300,"child_chunk_overlap":40}"#).unwrap();

    let from_req = resolve_effective_chunking(Some(&req_cfg), Some(&kb_cfg));
    assert_eq!(from_req.chunk_strategy, "recursive_character");
    assert_eq!(from_req.child_chunk_size, 300);
    assert_eq!(from_req.child_chunk_overlap, 40);

    let from_kb = resolve_effective_chunking(None, Some(&kb_cfg));
    assert_eq!(from_kb.chunk_strategy, "recursive_character");
    assert_eq!(from_kb.child_chunk_size, 384);
    assert_eq!(from_kb.child_chunk_overlap, 60);

    let defaults = resolve_effective_chunking(None, None);
    assert_eq!(defaults.chunk_strategy, "parent_child_markdown");
    assert_eq!(defaults.child_chunk_size, 500);
    assert_eq!(defaults.child_chunk_overlap, 80);
}

#[test]
fn recommend_chunking_distinguishes_markdown_tables_and_large_files() {
    let (s_md, sz_md, ov_md, reason_md) =
        recommend_chunking_from_sample("# 第一章\n正文\n## 1.1 细节\n内容", "markdown", 1024);
    assert_eq!(s_md, "parent_child_markdown");
    assert_eq!(sz_md, 512);
    assert_eq!(ov_md, 80);
    assert!(reason_md.contains("Markdown"));

    let (s_csv, sz_csv, ov_csv, _) =
        recommend_chunking_from_sample("a,b,c,d\n1,2,3,4\n5,6,7,8", "csv", 512);
    assert_eq!(s_csv, "recursive_character");
    assert_eq!(sz_csv, 384);
    assert_eq!(ov_csv, 60);

    let (s_big, sz_big, ov_big, reason_big) =
        recommend_chunking_from_sample("", "pdf", 3 * 1024 * 1024);
    assert_eq!(s_big, "parent_child_markdown");
    assert_eq!(sz_big, 640);
    assert_eq!(ov_big, 100);
    assert!(reason_big.contains("MB"));
}
