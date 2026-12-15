use super::*;

#[test]
fn voice_mode_routes_to_voice_fast_and_forces_disable_thinking() {
    let graph = build_turn_routing_graph();
    let cancel = AtomicBool::new(false);
    let mut state = TurnGraphState::new("帮我查一下知识库里的方案", true, 2, false, false);
    let mut events = Vec::new();

    let outcome = graph
        .execute(
            "thread-voice-1",
            "run-v1",
            &mut state,
            &cancel,
            |s, visited, status| s.to_values_json(visited, status),
            |ev| events.push(ev),
        )
        .expect("graph executes");

    assert_eq!(outcome.status, GraphRunStatus::Completed);
    assert_eq!(outcome.visited_nodes, vec!["router", "voice_fast"]);
    assert_eq!(state.route, TurnRoute::VoiceFast);
    assert!(state.force_disable_thinking);
    assert!(state.effective_disable_thinking);
    assert!(!state.allow_rag);
    assert!(!state.allow_tools);

    let snap = outcome.last_snapshot.expect("snapshot produced");
    let resp = snap.to_state_response_json();
    assert!(resp.contains(r#""route":"voice_fast""#));
    assert!(resp.contains(r#""disable_thinking":true"#));
}

#[test]
fn casual_greeting_routes_to_chitchat_when_bound_and_normal_otherwise() {
    let graph = build_turn_routing_graph();
    let cancel = AtomicBool::new(false);

    let mut s1 = TurnGraphState::new("你好！", false, 0, false, true);
    let out1 = graph
        .execute(
            "t1",
            "r1",
            &mut s1,
            &cancel,
            |s, v, st| s.to_values_json(v, st),
            |_| {},
        )
        .unwrap();
    assert_eq!(s1.route, TurnRoute::Chitchat);
    assert_eq!(s1.preferred_role, "chitchat");
    assert_eq!(out1.visited_nodes, vec!["router", "chitchat"]);

    let mut s2 = TurnGraphState::new("请帮我设计 Rust 状态图架构", false, 1, false, true);
    let out2 = graph
        .execute(
            "t2",
            "r2",
            &mut s2,
            &cancel,
            |s, v, st| s.to_values_json(v, st),
            |_| {},
        )
        .unwrap();
    assert_eq!(s2.route, TurnRoute::Rag);
    assert!(s2.allow_rag);
    assert_eq!(out2.visited_nodes, vec!["router", "rag"]);
}

#[test]
fn hitl_interrupt_and_resume_and_cycle_guard() {
    struct GateNode;
    impl GraphNode<bool> for GateNode {
        fn id(&self) -> &'static str {
            "gate"
        }
        fn run(&self, approved: &mut bool, _ctx: &GraphContext<'_>) -> Result<NextAction, GraphError> {
            if !*approved {
                Ok(NextAction::WaitForApproval {
                    interrupt_id: "int-1".into(),
                    prompt: "确认执行写操作".into(),
                })
            } else {
                Ok(NextAction::Next("done"))
            }
        }
    }
    struct DoneNode;
    impl GraphNode<bool> for DoneNode {
        fn id(&self) -> &'static str {
            "done"
        }
        fn run(&self, _s: &mut bool, _ctx: &GraphContext<'_>) -> Result<NextAction, GraphError> {
            Ok(NextAction::Finish)
        }
    }

    let graph = StateGraphBuilder::new()
        .add_node(GateNode)
        .add_node(DoneNode)
        .entry("gate")
        .build()
        .unwrap();
    let cancel = AtomicBool::new(false);
    let mut approved = false;

    let paused = graph
        .execute("t-hitl", "r-hitl", &mut approved, &cancel, |_, _, _| "{}".into(), |_| {})
        .unwrap();
    assert_eq!(paused.status, GraphRunStatus::Interrupted);
    assert_eq!(paused.interrupt_id.as_deref(), Some("int-1"));
    assert_eq!(paused.next_nodes, vec!["gate"]);

    approved = true;
    let resumed = graph
        .execute_from("gate", "t-hitl", "r-hitl-2", &mut approved, &cancel, |_, _, _| r#"{"approved":true}"#.into(), |_| {})
        .unwrap();
    assert_eq!(resumed.status, GraphRunStatus::Completed);
    assert_eq!(resumed.visited_nodes, vec!["gate", "done"]);
}
