"""工作流 Agent 模型解析器（独立于 app.bootstrap，避免 runs -> bootstrap 反向依赖）。"""

from __future__ import annotations

from app.infra.llm import get_chat_model, get_role_model, model_registry

from .state import ModelSelection, WorkflowModelDefaults, WorkflowModelRole
from .strategies import ChatModel


def workflow_model_defaults(user_id: int) -> WorkflowModelDefaults:
    """读取指定账号当前的角色默认模型绑定快照。"""
    bindings = model_registry.for_user(user_id).list_roles()
    roles: tuple[WorkflowModelRole, ...] = ("router", "chitchat", "normal", "reviewer")
    return {role: bindings[role] for role in roles if role in bindings}


def resolve_agent_model(role: WorkflowModelRole, selection: ModelSelection) -> ChatModel:
    """按角色与模型覆盖选择解析运行时 ChatModel（router/reviewer 自动关闭流式输出）。"""
    if selection.user_id is None:
        raise ValueError("模型选择缺少账号上下文")
    internal = role in ("router", "reviewer")
    if selection.model_id is None:
        return get_role_model(role, user_id=selection.user_id, disable_streaming=internal)
    return get_chat_model(
        selection.model_id,
        user_id=selection.user_id,
        with_fallback=not selection.is_override,
        disable_streaming=internal,
    )


__all__ = ["resolve_agent_model", "workflow_model_defaults"]
