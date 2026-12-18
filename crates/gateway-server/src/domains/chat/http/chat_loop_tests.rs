//! Unit tests covering chat SSE framing, assistant tool-call history formatting, tool result
//! record serialization, HITL pending interrupt DTO formatting, and `is_user_private_speaker_id`.

use serde_json::json;

use crate::domains::chat::http::tools::{
    build_assistant_tool_calls_message, build_tool_result_record_json,
    format_pending_interrupt_value,
};
use crate::http::GatewayApp;
use crate::modules::conversations_pg::{PgComplianceStatus, PgHitlRequestRecord};
use crate::modules::llm_stream::AccumulatedToolCall;
use crate::server::aligned::is_user_private_speaker_id;

#[test]
fn sse_frames_conform_to_web_and_android_contract() {
    let start = GatewayApp::format_sse_run_start("run_1", "thread_9", "msg_1");
    assert!(start.starts_with("id: 1-0\nevent: run_start\ndata: "));
    assert!(start.contains("\"run_id\":\"run_1\""));
    assert!(start.contains("\"thread_id\":\"thread_9\""));
    assert!(start.contains("\"message_id\":\"msg_1\""));

    let tc = GatewayApp::format_sse_tool_call(
        2,
        "run_1",
        "msg_1",
        "tc_1",
        "knowledge_search",
        r#"{"query":"rust"}"#,
    );
    assert!(tc.contains("event: tool_call\n"));
    assert!(tc.contains("\"tool_call_id\":\"tc_1\""));
    assert!(tc.contains("\"args\":{\"query\":\"rust\"}"));
    assert!(!tc.contains("arguments_delta"));

    let tr = GatewayApp::format_sse_tool_result(
        3,
        "run_1",
        "tc_1",
        "knowledge_search",
        "命中 1 条",
        false,
        Some(r#"[{"file_name":"guide.md","section_path":["入门"],"content":"内容"}]"#),
    );
    assert!(tr.contains("event: tool_result\n"));
    assert!(tr.contains("\"is_error\":false"));
    assert!(tr.contains("\"sources\":[{\"file_name\":\"guide.md\""));

    let intr = GatewayApp::format_sse_interrupt(
        4,
        "run_1",
        "hitl_1",
        "approval",
        "确认删除知识库",
        Some("此操作不可撤销"),
        r#"{"kind":"approval","title":"确认删除知识库"}"#,
    );
    assert!(intr.contains("event: interrupt\n"));
    assert!(intr.contains("\"interrupt_id\":\"hitl_1\""));
    assert!(intr.contains("\"kind\":\"approval\""));

    let title = GatewayApp::format_sse_thread_title(5, "run_1", "thread_9", "会话标题测试");
    assert!(title.contains("event: thread_title\n"));
    assert!(title.contains("\"title\":\"会话标题测试\""));

    let done = GatewayApp::format_sse_done(6, "run_1", "completed", Some("msg_1"), "stop", Some(120), Some(800));
    assert!(done.contains("event: done\n"));
    assert!(done.contains("\"status\":\"completed\""));
    assert!(done.contains("\"final_message_id\":\"msg_1\""));
    assert!(done.contains("\"ttft_ms\":120"));
}

#[test]
fn tool_messages_and_pending_interrupt_dto_match_expectations() {
    let calls = vec![AccumulatedToolCall {
        index: 0,
        id: "   ".to_string(),
        name: "get_current_time".to_string(),
        arguments: "".to_string(),
    }];
    let msg = build_assistant_tool_calls_message(1, "正在查询时间".to_string(), &calls);
    assert_eq!(msg.role, "assistant");
    let tc_json: serde_json::Value =
        serde_json::from_str(msg.tool_calls_json.as_deref().unwrap()).unwrap();
    assert_eq!(tc_json[0]["id"], "call_1_0");
    assert_eq!(tc_json[0]["function"]["arguments"], "{}");

    let rec_json = build_tool_result_record_json(
        "片段摘要",
        false,
        Some(r#"[{"file_name":"doc.txt","content":"正文"}]"#),
    );
    let parsed_res: serde_json::Value = serde_json::from_str(&rec_json).unwrap();
    assert_eq!(parsed_res["output"], "片段摘要");
    assert_eq!(parsed_res["is_error"], false);
    assert_eq!(parsed_res["sources"][0]["file_name"], "doc.txt");

    let hitl = PgHitlRequestRecord {
        id: "11111111-1111-1111-1111-111111111111".to_string(),
        thread_id: "22222222-2222-2222-2222-222222222222".to_string(),
        run_id: None,
        message_id: None,
        user_id: 42,
        action_type: "ask_human:input".to_string(),
        payload_json: json!({
            "kind": "input",
            "title": "请选择方案",
            "description": "方案 A 或方案 B",
            "options": ["方案 A", "方案 B"]
        })
        .to_string(),
        status: "pending".to_string(),
        compliance_status: PgComplianceStatus::Pending,
        compliance_reason: None,
        decision_by: None,
        decision_note: None,
        decided_at: None,
        created_at: 1700000000,
        updated_at: 1700000000,
    };
    let dto = format_pending_interrupt_value(&hitl);
    assert_eq!(dto["interrupt_id"], "11111111-1111-1111-1111-111111111111");
    assert_eq!(dto["kind"], "input");
    assert_eq!(dto["title"], "请选择方案");
    assert_eq!(dto["payload"]["options"][1], "方案 B");
}

#[test]
fn private_speaker_id_detection_matches_tenant_prefix_rule() {
    assert!(is_user_private_speaker_id("u1_1797552200abcd"));
    assert!(is_user_private_speaker_id("u42_abc"));
    assert!(!is_user_private_speaker_id("my_voice"));
    assert!(!is_user_private_speaker_id("my_voice_bright"));
    assert!(!is_user_private_speaker_id("user_1"));
    assert!(!is_user_private_speaker_id("u_abc"));
}

#[test]
fn chat_tools_schema_and_argument_parsing_handle_malformed_inputs_gracefully() {
    use crate::domains::chat::http::tools::{build_chat_tools_json, parse_tool_args_object};

    let without_kb: serde_json::Value =
        serde_json::from_str(&build_chat_tools_json(false)).expect("valid tools json");
    let names_no_kb: Vec<&str> = without_kb
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["function"]["name"].as_str())
        .collect();
    assert!(names_no_kb.contains(&"ask_human"));
    assert!(names_no_kb.contains(&"get_current_time"));
    assert!(!names_no_kb.contains(&"knowledge_search"));

    let with_kb: serde_json::Value =
        serde_json::from_str(&build_chat_tools_json(true)).expect("valid tools json with kb");
    let names_with_kb: Vec<&str> = with_kb
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["function"]["name"].as_str())
        .collect();
    assert!(names_with_kb.contains(&"knowledge_search"));

    // Malformed / non-object tool arguments must safely fall back to empty object instead of panicking
    assert_eq!(parse_tool_args_object("not json"), json!({}));
    assert_eq!(parse_tool_args_object("[1,2,3]"), json!({}));
    assert_eq!(parse_tool_args_object(r#"{"query":"rust"}"#)["query"], "rust");
}

#[test]
fn turn_graph_state_tracks_loop_transitions_and_error_rollback_metadata() {
    use std::sync::atomic::AtomicBool;
    use ai_runtime::graph::{build_turn_routing_graph, GraphRunStatus, TurnGraphState, TurnRoute};

    let graph = build_turn_routing_graph();
    let cancel = AtomicBool::new(false);
    let mut events_count = 0usize;

    // 1. Voice mode must force fast path: disable thinking, forbid RAG and tools
    let mut voice_state = TurnGraphState::new("你好", true, 2, false, true);
    let voice_outcome = graph
        .execute(
            "th_voice_1",
            "run_v1",
            &mut voice_state,
            &cancel,
            |s, visited, status| s.to_values_json(visited, status),
            |_| {
                events_count += 1;
            },
        )
        .expect("voice routing graph");
    assert_eq!(voice_outcome.status, GraphRunStatus::Completed);
    assert!(events_count >= 2, "graph must emit node lifecycle events");
    assert_eq!(voice_state.route, TurnRoute::VoiceFast);
    assert!(voice_state.effective_disable_thinking);
    assert!(!voice_state.allow_rag);
    assert!(!voice_state.allow_tools);

    // 2. Normal chat turn state serialization across Running -> Interrupted -> Error
    let mut state = TurnGraphState::new("帮我查询当前时间", false, 0, false, false);
    let visited_running = vec!["router".to_string(), "llm_stream".to_string()];
    let running_val: serde_json::Value =
        serde_json::from_str(&state.to_values_json(&visited_running, GraphRunStatus::Running))
            .expect("valid running json");
    assert_eq!(running_val["status"], "running");
    assert_eq!(running_val["visited_nodes"], json!(["router", "llm_stream"]));

    let visited_interrupted = vec![
        "router".to_string(),
        "llm_stream".to_string(),
        "ask_human".to_string(),
    ];
    let intr_val: serde_json::Value = serde_json::from_str(
        &state.to_values_json(&visited_interrupted, GraphRunStatus::Interrupted),
    )
    .expect("valid interrupted json");
    assert_eq!(intr_val["status"], "interrupted");

    state.finish_reason = Some("upstream_error".to_string());
    let err_val: serde_json::Value =
        serde_json::from_str(&state.to_values_json(&visited_interrupted, GraphRunStatus::Error))
            .expect("valid error json");
    assert_eq!(err_val["status"], "error");
    assert_eq!(err_val["finish_reason"], "upstream_error");
}
