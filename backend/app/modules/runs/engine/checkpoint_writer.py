# 负责将并行合规拦截结果与合规放行耗时回写到 LangGraph Checkpoint，与 SSE 事件翻译解耦。

from __future__ import annotations

from typing import Any
from uuid import uuid4

from langchain_core.messages import AIMessage, BaseMessage, HumanMessage, RemoveMessage
from langgraph.graph.state import CompiledStateGraph

from .compliance_monitor import build_violation_notice
from .schemas import ReviewDecision
from .turn_timing import complete_turn_message, latest_assistant_reply, latest_user_message

_TERMINAL_REPLY_NODES = frozenset({"chitchat", "normal"})


async def persist_compliance_violation(
    graph: CompiledStateGraph,
    config: dict[str, Any],
    *,
    verdict: ReviewDecision,
    target_message_id: str = "",
    incoming_user_message: HumanMessage | None = None,
) -> dict[str, Any]:
    """从检查点移除违规原文并落盘合规告警卡片占位，返回下发给前端的事件载荷字段。"""
    violated_rules, notice = build_violation_notice(verdict)
    blocked_id = f"compliance_blocked_{uuid4().hex[:12]}"
    resolved_target_id = target_message_id

    snapshot = await graph.aget_state(config)
    values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}
    messages: list[BaseMessage] = list(values.get("messages") or [])

    patch_messages: list[BaseMessage] = []
    # 先写入/更新本轮用户消息（放在违规卡片之前），确保即使在 __start__ 挂起写尚未落库时历史顺序仍为 [user, assistant]。
    completed_turn = complete_turn_message(messages)
    if completed_turn is not None:
        patch_messages.append(completed_turn)
    elif incoming_user_message is not None:
        existing_latest_user = latest_user_message(messages)
        already_persisted = (
            existing_latest_user is not None
            and (
                (incoming_user_message.id and existing_latest_user.id == incoming_user_message.id)
                or existing_latest_user.content == incoming_user_message.content
                and existing_latest_user.additional_kwargs.get("turn_started_at")
                == incoming_user_message.additional_kwargs.get("turn_started_at")
            )
        )
        if not already_persisted:
            completed_incoming = complete_turn_message([incoming_user_message])
            patch_messages.append(completed_incoming or incoming_user_message)
            messages.append(incoming_user_message)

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
            await graph.aupdate_state(config, update_values, as_node=pending_reply_node)
        elif next_nodes or not values.get("messages"):
            # 在路由阶段或首帧前即被输入预审拦截时，以终态回复节点身份落盘并将图推进至 END。
            await graph.aupdate_state(config, update_values, as_node="normal")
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
