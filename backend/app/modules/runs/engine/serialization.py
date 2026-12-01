# 把多种 LangChain 载荷归一化为协议允许的文本、工具来源和快照。历史投影和实时事件共用这些规则。

from typing import Any

from langchain_core.messages import ToolMessage

from app.modules.runs.engine.schemas import InterruptPayload, KnowledgeSource


# 提取进度工具发布的短文本，避免把参数对象直接提升为用户正文。
def extract_progress_text(args: Any) -> str | None:
    text = args.get("text") if isinstance(args, dict) else None
    if not isinstance(text, str):
        return None
    text = text.strip()
    return text if 0 < len(text) <= 400 else None


# 从工具消息的 artifact 校验来源快照，历史与实时输出可复用。
def knowledge_sources(message: ToolMessage) -> list[KnowledgeSource]:
    if message.name != "search_knowledge_base" or not isinstance(message.artifact, list):
        return []
    return [KnowledgeSource.model_validate(item) for item in message.artifact]


# 识别显式标记的图内控制消息，以便从用户历史中排除。
def is_internal_message(msg: Any) -> bool:
    """判断是否为系统内部流转消息（如审核层打回重答指令），不对前端用户渲染"""
    additional = getattr(msg, "additional_kwargs", None)
    return isinstance(additional, dict) and bool(additional.get("internal"))


# 兼容 LangGraph 中断对象的不同 ID 和载荷形态，收敛成前端卡片字段。
def _normalize_interrupt(item: Any, task_id: Any) -> InterruptPayload:
    """将单条原始 LangGraph Interrupt 对象规范化为标准协议模型"""
    raw_value = getattr(item, "value", item)
    fallback_id = str(getattr(item, "id", None) or task_id or "interrupt")

    if not isinstance(raw_value, dict):
        text = str(raw_value)
        return InterruptPayload(
            interrupt_id=fallback_id,
            kind="approval",
            title="需要人工确认",
            description=text,
            payload={"raw": text},
        )

    kind = raw_value.get("kind", "approval")
    if kind not in ("approval", "edit", "input"):
        kind = "approval"

    raw_payload = raw_value.get("payload")
    return InterruptPayload(
        interrupt_id=str(getattr(item, "id", None) or raw_value.get("interrupt_id") or fallback_id),
        kind=kind,
        title=str(raw_value.get("title") or "需要人工确认"),
        description=raw_value.get("description"),
        payload=raw_payload if isinstance(raw_payload, dict) else raw_value,
    )


# 从检查点找到可恢复的未决人工输入，供开流检查和页面刷新共用。
def extract_pending_interrupt(snapshot: Any) -> InterruptPayload | None:
    """从 LangGraph StateSnapshot 中提取首个未决 HITL Interrupt"""
    if snapshot is None:
        return None
    for task in getattr(snapshot, "tasks", None) or ():
        task_id = getattr(task, "id", None)
        for item in getattr(task, "interrupts", None) or ():
            return _normalize_interrupt(item, task_id)
    return None


# 递归转换嵌套值，为 HTTP JSON 序列化准备数据。
def _safe_json_value(val: Any) -> Any:
    if val is None or isinstance(val, (str, int, float, bool)):
        return val
    if isinstance(val, list):
        return [_safe_json_value(item) for item in val]
    if isinstance(val, dict):
        return {str(k): _safe_json_value(v) for k, v in val.items()}
    return str(val)


# 从字符串或标准内容块提取文本，兼容模型提供商的输出结构。
def extract_message_text(content: Any) -> str:
    """兼容字符串与结构化内容块列表，提取纯正文文本"""
    if isinstance(content, str):
        return content
    if not isinstance(content, list):
        return str(content) if content is not None else ""

    parts: list[str] = []
    for item in content:
        if isinstance(item, str):
            parts.append(item)
        elif isinstance(item, dict) and item.get("type") == "text":
            parts.append(str(item.get("text", "")))
    return "".join(parts)


# 提取提供商的独立推理字段，交由事件或历史投影决定如何展示。
def extract_message_reasoning(msg: Any) -> str | None:
    """兼容不同 Provider 的思考字段（additional_kwargs.reasoning_content 与 content 思考块）"""
    additional = getattr(msg, "additional_kwargs", None)
    if isinstance(additional, dict) and additional.get("reasoning_content"):
        return str(additional["reasoning_content"])

    content = getattr(msg, "content", None)
    if not isinstance(content, list):
        return None

    parts = [
        str(item.get("thinking") or item.get("reasoning") or item.get("text") or "")
        for item in content
        if isinstance(item, dict) and item.get("type") in ("thinking", "reasoning")
    ]
    joined = "".join(p for p in parts if p)
    return joined or None


# 为诊断接口重建消息摘要，不直接返回 LangGraph 对象。
def serialize_state_values(values: dict[str, Any]) -> dict[str, Any]:
    """将 LangGraph state.values 转为可安全 JSON 序列化的调试快照"""
    serialized: dict[str, Any] = {}
    for key, val in values.items():
        if key == "messages" and isinstance(val, list):
            serialized[key] = [
                {
                    "type": getattr(m, "type", type(m).__name__),
                    "id": getattr(m, "id", None),
                    "internal": is_internal_message(m),
                    "content": extract_message_text(getattr(m, "content", "")),
                    "tool_calls": getattr(m, "tool_calls", None) or None,
                }
                for m in val
            ]
        else:
            serialized[key] = _safe_json_value(val)
    return serialized
