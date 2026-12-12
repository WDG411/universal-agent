# 负责将轮次耗时与回复后异步合规审核结果回写到 LangGraph Checkpoint，与 SSE 事件翻译解耦。

from __future__ import annotations

from typing import Any
from uuid import uuid4

from langchain_core.messages import AIMessage, BaseMessage, HumanMessage, RemoveMessage
from langgraph.errors import InvalidUpdateError
from langgraph.graph.state import CompiledStateGraph

from .compliance_monitor import build_violation_notice
from .schemas import ReviewDecision
from .serialization import extract_pending_interrupt
from .turn_timing import complete_turn_message, latest_assistant_reply, latest_user_message

_TERMINAL_REPLY_NODES = frozenset({"chitchat", "normal"})


async def persist_turn_completed(
    graph: CompiledStateGraph,
    config: dict[str, Any],
) -> None:
    """本轮正文输出结束后立刻写入耗时并重置上轮遗留审核评语，不等待后台合规审核完成。"""
    if not hasattr(graph, "aupdate_state"):
        return
    snapshot = await graph.aget_state(config)
    # 存在未决 HITL 中断或后续待执行节点时本轮尚未结束，跳过检查点落盘避免歧义写入。
    if snapshot is not None and (
        extract_pending_interrupt(snapshot) is not None
        or getattr(snapshot, "next", None)
    ):
        return
    values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}
    messages: list[BaseMessage] = list(values.get("messages") or [])
    update: dict[str, Any] = {
        "review_passed": True,
        "review_comment": "",
        "review_violated_rules": [],
        "review_feedback_msg_id": "",
    }
    completed_turn = complete_turn_message(messages)
    if completed_turn is not None:
        update["messages"] = [completed_turn]
    try:
        await graph.aupdate_state(config, update)
    except InvalidUpdateError:
        # 多分支并行图在终态未指定 as_node 时会触发歧义校验，优先取最近一次写入节点完成落盘。
        writes = (snapshot.metadata or {}).get("writes") if snapshot else None
        last_node = next(iter(writes), None) if isinstance(writes, dict) and writes else None
        if last_node and last_node in getattr(graph, "nodes", ()):
            await graph.aupdate_state(config, update, as_node=last_node)


async def persist_compliance_violation(
    graph: CompiledStateGraph,
    config: dict[str, Any],
    *,
    verdict: ReviewDecision,
    target_message_id: str = "",
    incoming_user_message: HumanMessage | None = None,
) -> dict[str, Any]:
    """将检查点中对应违规消息原地替换为合规告警卡片占位，返回下发给前端的事件载荷字段。"""
    violated_rules, notice = build_violation_notice(verdict)
    resolved_target_id = target_message_id

    snapshot = await graph.aget_state(config)
    values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}
    messages: list[BaseMessage] = list(values.get("messages") or [])

    patch_messages: list[BaseMessage] = []
    # 仅在当前仍处于同一轮（尚无后续新轮次）时补写耗时或未落盘的用户消息。
    latest_ai = latest_assistant_reply(messages)
    target_exists = bool(
        resolved_target_id and any(getattr(m, "id", None) == resolved_target_id for m in messages)
    )
    is_latest_turn = (
        not resolved_target_id
        or latest_ai is None
        or str(latest_ai.id or "") == resolved_target_id
    )

    if is_latest_turn:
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

    violation_meta = {
        "violated_rules": violated_rules,
        "reason": verdict.comment,
        "notice": notice,
    }

    if target_exists:
        # 使用相同 message_id 原地覆写，LangGraph add_messages 会在原位替换，
        # 即使后台审核期间用户已开启下一轮对话，也不会打乱历史消息顺序或误删新轮次回复。
        blocked_id = resolved_target_id
        patch_messages.append(
            AIMessage(
                id=blocked_id,
                content="",
                additional_kwargs={"compliance_violation": violation_meta},
            )
        )
    else:
        blocked_id = f"compliance_blocked_{uuid4().hex[:12]}"
        if is_latest_turn and latest_ai is not None and latest_ai.id:
            patch_messages.append(RemoveMessage(id=latest_ai.id))
            if not resolved_target_id:
                resolved_target_id = str(latest_ai.id)
        patch_messages.append(
            AIMessage(
                id=blocked_id,
                content="",
                additional_kwargs={"compliance_violation": violation_meta},
            )
        )

    if hasattr(graph, "aupdate_state"):
        update_values: dict[str, Any] = {"messages": patch_messages}
        if is_latest_turn:
            update_values.update(
                {
                    "review_passed": False,
                    "review_comment": verdict.comment,
                    "review_violated_rules": violated_rules,
                    "review_feedback_msg_id": "",
                }
            )
        next_nodes = list(snapshot.next) if snapshot and getattr(snapshot, "next", None) else []
        pending_reply_node = next((node for node in next_nodes if node in _TERMINAL_REPLY_NODES), None)
        if pending_reply_node is not None:
            await graph.aupdate_state(config, update_values, as_node=pending_reply_node)
        elif next_nodes or not values.get("messages"):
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
    target_message_id: str | None = None,
) -> None:
    """合规放行后在检查点写入本轮审核评语与 review_passed=True；若已有更新轮次则不覆盖新轮状态。"""
    if not hasattr(graph, "aupdate_state"):
        return
    snapshot = await graph.aget_state(config)
    values = snapshot.values if snapshot and isinstance(snapshot.values, dict) else {}
    messages: list[BaseMessage] = list(values.get("messages") or [])
    if target_message_id:
        latest_ai = latest_assistant_reply(messages)
        if latest_ai is not None and str(latest_ai.id or "") != target_message_id:
            return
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
