# 负责将并行合规拦截结果与合规放行耗时回写到 LangGraph Checkpoint，与 SSE 事件翻译解耦。

from __future__ import annotations

from typing import Any
from uuid import uuid4

from langchain_core.messages import AIMessage, BaseMessage, RemoveMessage
from langgraph.graph.state import CompiledStateGraph

from .compliance_monitor import build_violation_notice
from .schemas import ReviewDecision
from .turn_timing import complete_turn_message, latest_assistant_reply

_TERMINAL_REPLY_NODES = frozenset({"chitchat", "normal"})


async def persist_compliance_violation(
    graph: CompiledStateGraph,
    config: dict[str, Any],
    *,
    verdict: ReviewDecision,
    target_message_id: str = "",
) -> dict[str, Any]:
    """从检查点移除违规原文并落盘合规告警卡片占位，返回下发给前端的事件载荷字段。"""
    violated_rules, notice = build_violation_notice(verdict)
    blocked_id = f"compliance_blocked_{uuid4().hex[:12]}"
    resolved_target_id = target_message_id

    snapshot = await graph.aget_state(config)
    values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}
    messages: list[BaseMessage] = list(values.get("messages") or [])

    patch_messages: list[BaseMessage] = []
    latest_ai = latest_assistant_reply(messages)
    removed_ids: set[str] = set()
    if latest_ai is not None and latest_ai.id:
        patch_messages.append(RemoveMessage(id=latest_ai.id))
        removed_ids.add(str(latest_ai.id))
        if not resolved_target_id:
            resolved_target_id = str(latest_ai.id)
    if resolved_target_id and resolved_target_id not in removed_ids and any(
        getattr(m, "id", None) == resolved_target_id for m in messages
    ):
        patch_messages.append(RemoveMessage(id=resolved_target_id))

    patch_messages.append(
        AIMessage(
            id=blocked_id,
            content="",
            additional_kwargs={
                "compliance_violation": {
                    "violated_rules": violated_rules,
                    "reason": verdict.comment,
                    "notice": notice,
                },
            },
        )
    )
    completed_turn = complete_turn_message(messages)
    if completed_turn is not None:
        patch_messages.append(completed_turn)

    if hasattr(graph, "aupdate_state"):
        update_values: dict[str, Any] = {
            "messages": patch_messages,
            "review_passed": False,
            "review_comment": verdict.comment,
            "review_violated_rules": violated_rules,
            "review_feedback_msg_id": "",
        }
        next_nodes = list(snapshot.next) if snapshot and getattr(snapshot, "next", None) else []
        pending_reply_node = next((node for node in next_nodes if node in _TERMINAL_REPLY_NODES), None)
        if pending_reply_node is not None:
            # 流中途被取消时检查点仍停在回复节点；以该节点身份回写，将图状态干净推进至 END。
            await graph.aupdate_state(config, update_values, as_node=pending_reply_node)
        else:
            await graph.aupdate_state(config, update_values)

    return {
        "message_id": resolved_target_id,
        "blocked_message_id": blocked_id,
        "violated_rules": violated_rules,
        "reason": verdict.comment,
        "notice": notice,
    }


async def persist_turn_approved(
    graph: CompiledStateGraph,
    config: dict[str, Any],
    *,
    comment: str = "",
) -> None:
    """合规放行后在检查点写入本轮耗时与 review_passed=True。"""
    if not hasattr(graph, "aupdate_state"):
        return
    snapshot = await graph.aget_state(config)
    values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}
    messages: list[BaseMessage] = list(values.get("messages") or [])
    update: dict[str, Any] = {
        "review_passed": True,
        "review_violated_rules": [],
        "review_feedback_msg_id": "",
    }
    if comment:
        update["review_comment"] = comment
    completed_turn = complete_turn_message(messages)
    if completed_turn is not None:
        update["messages"] = [completed_turn]
    await graph.aupdate_state(config, update)
