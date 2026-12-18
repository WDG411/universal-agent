use super::*;

#[tokio::test]
async fn test_extract_document_text_allows_plain_markdown() {
    let md = b"# Title\r\nHello world\r\n";
    let text = extract_document_text(md, "notes.md", "text/markdown")
        .await
        .expect("plain md");
    assert_eq!(text, "# Title\nHello world\n");
}

#[tokio::test]
async fn test_extract_document_text_rejects_binary_pdf_and_docx_without_mineru() {
    let pdf_err = extract_document_text_with_options(
        b"%PDF-1.7\n\xFF\xFE",
        "report.pdf",
        "application/pdf",
        None,
        None,
    )
    .await
    .expect_err("pdf without mineru must error");
    assert!(pdf_err.contains("MINERU_API_URL"));

    let docx_err = extract_document_text_with_options(
        b"PK\x03\x04\x14\x00\x06\x00",
        "doc.docx",
        "docx",
        Some("   "),
        None,
    )
    .await
    .expect_err("docx without mineru must error");
    assert!(docx_err.contains("MINERU_API_URL"));

    let no_token_err = extract_document_text_with_options(
        b"%PDF-1.7\n\xFF\xFE",
        "report.pdf",
        "application/pdf",
        Some("http://127.0.0.1:9/parse"),
        None,
    )
    .await
    .expect_err("pdf with mineru_url but missing personal token must error");
    assert!(no_token_err.contains("未配置个人 MinerU Token"));
}

#[tokio::test]
async fn test_call_mineru_parse_api_rejects_empty_personal_token() {
    let err = call_mineru_parse_api(
        "http://127.0.0.1:9/parse",
        b"%PDF-1.7",
        "report.pdf",
        "pdf",
        "   ",
    )
    .await
    .expect_err("empty personal token must error");
    assert!(err.contains("未配置个人 MinerU Token"));
}

#[test]
fn is_binary_document_detects_magic_bytes_and_short_normalized_types() {
    assert!(is_binary_document(b"%PDF-1.7", "x.bin", "bin"));
    assert!(is_binary_document(b"raw", "x.bin", "docx"));
    assert!(is_binary_document(b"raw", "x.bin", "pptx"));
    assert!(is_binary_document(b"raw", "photo.png", "png"));
    assert!(!is_binary_document(b"# Hello\nworld", "guide.md", "markdown"));
    assert!(!is_binary_document(b"col1,col2\n1,2", "data.csv", "csv"));
}

#[test]
fn chunk_document_with_config_honors_recursive_character_and_markdown_window_bounds() {
    let long_body = "段落内容测试文字。".repeat(80); // 720 chars
    let recursive_cfg = KnowledgeChunkingParams {
        chunk_strategy: "recursive_character".to_string(),
        child_chunk_size: 200,
        child_chunk_overlap: 40,
    };
    let rec_chunks = chunk_document_with_config(&long_body, "plain.txt", &recursive_cfg);
    assert_eq!(rec_chunks.len(), 1);
    assert!(rec_chunks[0].section_path.is_empty());
    assert!(rec_chunks[0].children.len() >= 4);
    for child in &rec_chunks[0].children {
        assert!(child.chars().count() <= 200);
    }

    let md = format!("# 总览\n{}\n## 细节\n{}", "一二三四五".repeat(50), "六七八九十".repeat(50));
    let md_cfg = KnowledgeChunkingParams {
        chunk_strategy: "parent_child_markdown".to_string(),
        child_chunk_size: 160,
        child_chunk_overlap: 20,
    };
    let md_chunks = chunk_document_with_config(&md, "spec.md", &md_cfg);
    assert_eq!(md_chunks.len(), 2);
    assert_eq!(md_chunks[0].section_path, vec!["总览".to_string()]);
    assert_eq!(
        md_chunks[1].section_path,
        vec!["总览".to_string(), "细节".to_string()]
    );
    for parent in &md_chunks {
        assert!(parent.children.len() >= 2);
        for child in &parent.children {
            assert!(child.chars().count() <= 160);
        }
    }
}
