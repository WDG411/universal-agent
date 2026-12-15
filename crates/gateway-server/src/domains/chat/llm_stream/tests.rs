use super::*;

#[test]
fn parses_plain_content_delta() {
    let line = r#"{"id":"chatcmpl-1","choices":[{"index":0,"delta":{"content":"你好，世界"},"finish_reason":null}]}"#;
    let events = parse_openai_sse_data_line(line);
    assert_eq!(
        events,
        vec![LlmStreamEvent::ContentDelta("你好，世界".to_string())]
    );
}

#[test]
fn separates_reasoning_content_and_content() {
    let line = r#"{"choices":[{"index":0,"delta":{"reasoning_content":"先分析需求...","content":"结论如下"},"finish_reason":null}]}"#;
    let events = parse_openai_sse_data_line(line);
    assert_eq!(
        events,
        vec![
            LlmStreamEvent::ReasoningDelta("先分析需求...".to_string()),
            LlmStreamEvent::ContentDelta("结论如下".to_string()),
        ]
    );
}

#[test]
fn parses_incremental_tool_call_fragments() {
    let chunk1 = r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_abc","type":"function","function":{"name":"search_knowledge_base","arguments":"{\"query\":"}}]},"finish_reason":null}]}"#;
    let chunk2 = r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"Rust 网关\"}"}}]},"finish_reason":null}]}"#;
    let chunk3 = r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#;

    let e1 = parse_openai_sse_data_line(chunk1);
    assert_eq!(
        e1,
        vec![LlmStreamEvent::ToolCallDelta {
            index: 0,
            id: Some("call_abc".to_string()),
            name: Some("search_knowledge_base".to_string()),
            arguments_delta: "{\"query\":".to_string(),
        }]
    );

    let e2 = parse_openai_sse_data_line(chunk2);
    assert_eq!(
        e2,
        vec![LlmStreamEvent::ToolCallDelta {
            index: 0,
            id: None,
            name: None,
            arguments_delta: "\"Rust 网关\"}".to_string(),
        }]
    );

    let e3 = parse_openai_sse_data_line(chunk3);
    assert_eq!(
        e3,
        vec![LlmStreamEvent::Done {
            finish_reason: "tool_calls".to_string()
        }]
    );

    // Verify reassembly via apply_event_to_state
    let mut content = String::new();
    let mut reasoning = String::new();
    let mut tc_map = BTreeMap::new();
    let (mut pt, mut ct, mut tt) = (0, 0, 0);
    let mut fr = String::new();
    for ev in e1.into_iter().chain(e2).chain(e3) {
        apply_event_to_state(
            &ev,
            &mut content,
            &mut reasoning,
            &mut tc_map,
            &mut pt,
            &mut ct,
            &mut tt,
            &mut fr,
        );
    }
    assert_eq!(fr, "tool_calls");
    assert_eq!(tc_map.len(), 1);
    let tc = &tc_map[&0];
    assert_eq!(tc.id, "call_abc");
    assert_eq!(tc.name, "search_knowledge_base");
    assert_eq!(tc.arguments, r#"{"query":"Rust 网关"}"#);
}

#[test]
fn parses_usage_and_done_sentinel() {
    let usage_line = r#"{"choices":[],"usage":{"prompt_tokens":120,"completion_tokens":45,"total_tokens":165}}"#;
    let events = parse_openai_sse_data_line(usage_line);
    assert_eq!(
        events,
        vec![LlmStreamEvent::Usage {
            prompt_tokens: 120,
            completion_tokens: 45,
            total_tokens: 165,
        }]
    );

    let done_events = parse_openai_sse_data_line("[DONE]");
    assert_eq!(
        done_events,
        vec![LlmStreamEvent::Done {
            finish_reason: "stop".to_string()
        }]
    );

    // Also tolerates leading `data:` prefix
    let prefixed = parse_openai_sse_data_line("data: [DONE]");
    assert_eq!(prefixed, done_events);
}

#[test]
fn tolerates_invalid_json_and_empty_lines() {
    assert!(parse_openai_sse_data_line("").is_empty());
    assert!(parse_openai_sse_data_line("   ").is_empty());
    assert!(parse_openai_sse_data_line("{not valid json").is_empty());
    assert!(parse_openai_sse_data_line("null").is_empty());
    assert!(parse_openai_sse_data_line(r#"{"choices":[]}"#).is_empty());
}

#[test]
fn builds_payload_with_temperature_max_tokens_and_disable_thinking() {
    let req = StreamChatRequest {
        provider: "dashscope".to_string(),
        base_url: String::new(),
        api_key: Some("sk-test".to_string()),
        model: "qwen3-235b".to_string(),
        messages: vec![StreamChatMessage::new("user", "hi")],
        temperature: Some(0.3),
        max_tokens: Some(1024),
        disable_thinking: true,
        tools_json: None,
        include_usage: true,
        timeout_secs: 60,
    };
    let payload = build_stream_request_payload(&req);
    let parsed = parse_json(&payload).expect("valid JSON payload");
    assert_eq!(parsed.get_str("model"), Some("qwen3-235b"));
    assert_eq!(parsed.get_bool("stream"), Some(true));
    assert_eq!(parsed.get("temperature").and_then(|v| v.as_f64()), Some(0.3));
    assert_eq!(parsed.get_u64("max_tokens"), Some(1024));
    assert_eq!(parsed.get_bool("enable_thinking"), Some(false));
    assert_eq!(
        req.chat_completions_url().unwrap(),
        "https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions"
    );

    let ollama_req = StreamChatRequest {
        provider: "ollama".to_string(),
        ..req
    };
    let ollama_payload = build_stream_request_payload(&ollama_req);
    let parsed_ollama = parse_json(&ollama_payload).expect("valid ollama JSON");
    assert_eq!(parsed_ollama.get_bool("think"), Some(false));
    assert_eq!(parsed_ollama.get("enable_thinking"), None);
}
