# 把多种 LangChain 载荷归一化为协议允许的文本、工具来源和快照。历史投影和实时事件共用这些规则。

from typing import Any  # 引入 Any，供下文使用。

from langchain_core.messages import ToolMessage  # 识别或构造工具执行结果。

from app.modules.runs.engine.schemas import InterruptPayload, KnowledgeSource  # 引入供本文件共用的 InterruptPayload、KnowledgeSource。


# 提取进度工具发布的短文本，避免把参数对象直接提升为用户正文。
def extract_progress_text(args: Any) -> str | None:  # 提取进度工具发布的短文本，避免把参数对象直接提升为用户正文。
    text = args.get("text") if isinstance(args, dict) else None  # 按当前条件为text选择对应值。
    if not isinstance(text, str):  # 仅当条件成立时执行：未满足isinstance 的结果。
        return None  # 返回空值。
    text = text.strip()  # 清理边缘的字符，结果存入text。
    return text if 0 < len(text) <= 400 else None  # 返回按条件选取的结果。


# 从工具消息的 artifact 校验来源快照，历史与实时输出可复用。
def knowledge_sources(message: ToolMessage) -> list[KnowledgeSource]:  # 从工具消息的 artifact 校验来源快照，历史与实时输出可复用。
    # 仅当条件成立时执行：消息正文的 name不同于「search_knowledge_base」或未满足isinstance 的结果。
    if message.name != "search_knowledge_base" or not isinstance(message.artifact, list):
        return []  # 返回有序列表。
    return [KnowledgeSource.model_validate(item) for item in message.artifact]  # 返回逐项生成的列表。


# 识别显式标记的图内控制消息，以便从用户历史中排除。
def is_internal_message(msg: Any) -> bool:  # 识别显式标记的图内控制消息，以便从用户历史中排除。
    """判断是否为系统内部流转消息（如审核层打回重答指令），不对前端用户渲染"""
    additional = getattr(msg, "additional_kwargs", None)  # getattr 的结果，结果存入additional。
    return isinstance(additional, dict) and bool(additional.get("internal"))  # 返回isinstance 的结果且bool 的结果。


# 兼容 LangGraph 中断对象的不同 ID 和载荷形态，收敛成前端卡片字段。
def _normalize_interrupt(item: Any, task_id: Any) -> InterruptPayload:  # 兼容 LangGraph 中断对象的不同 ID 和载荷形态，收敛成前端卡片字段。
    """将单条原始 LangGraph Interrupt 对象规范化为标准协议模型"""
    raw_value = getattr(item, "value", item)  # getattr 的结果，结果存入raw_value。
    fallback_id = str(getattr(item, "id", None) or task_id or "interrupt")  # 转换为字符串，结果存入fallback_id。

    if not isinstance(raw_value, dict):  # 仅当条件成立时执行：未满足isinstance 的结果。
        text = str(raw_value)  # 转换为字符串，结果存入text。
        return InterruptPayload(  # 返回创建 InterruptPayload 实例。
            interrupt_id=fallback_id,  # 提供待恢复中断 ID。
            kind="approval",  # 提供类型标识。
            title="需要人工确认",  # 提供展示标题。
            description=text,  # 提供可读约束说明。
            payload={"raw": text},  # 提供结构化载荷。
        )  # 结束 InterruptPayload 的参数列表。

    kind = raw_value.get("kind", "approval")  # 查找指定键并允许按默认值处理缺失，结果存入类型标识。
    if kind not in ("approval", "edit", "input"):  # 仅当条件成立时执行：类型标识不在有序元组。
        kind = "approval"  # 设置类型标识。

    raw_payload = raw_value.get("payload")  # 查找指定键并允许按默认值处理缺失，结果存入raw_payload。
    return InterruptPayload(  # 返回创建 InterruptPayload 实例。
        interrupt_id=str(getattr(item, "id", None) or raw_value.get("interrupt_id") or fallback_id),  # 提供待恢复中断 ID。
        kind=kind,  # 提供类型标识。
        title=str(raw_value.get("title") or "需要人工确认"),  # 提供展示标题。
        description=raw_value.get("description"),  # 提供可读约束说明。
        payload=raw_payload if isinstance(raw_payload, dict) else raw_value,  # 提供结构化载荷。
    )  # 结束 InterruptPayload 的参数列表。


# 从检查点找到可恢复的未决人工输入，供开流检查和页面刷新共用。
def extract_pending_interrupt(snapshot: Any) -> InterruptPayload | None:  # 从检查点找到可恢复的未决人工输入，供开流检查和页面刷新共用。
    """从 LangGraph StateSnapshot 中提取首个未决 HITL Interrupt"""
    if snapshot is None:  # 仅当条件成立时执行：snapshot指向空值。
        return None  # 返回空值。
    for task in getattr(snapshot, "tasks", None) or ():  # 逐项处理getattr 的结果或有序元组中的 task。
        task_id = getattr(task, "id", None)  # getattr 的结果，结果存入图任务 ID。
        for item in getattr(task, "interrupts", None) or ():  # 逐项处理getattr 的结果或有序元组中的 item。
            return _normalize_interrupt(item, task_id)  # 返回_normalize_interrupt 的结果。
    return None  # 返回空值。


# 递归转换嵌套值，为 HTTP JSON 序列化准备数据。
def _safe_json_value(val: Any) -> Any:  # 递归转换嵌套值，为 HTTP JSON 序列化准备数据。
    if val is None or isinstance(val, (str, int, float, bool)):  # 仅当条件成立时执行：val指向空值或isinstance 的结果。
        return val  # 返回val。
    if isinstance(val, list):  # 仅当条件成立时执行：isinstance 的结果。
        return [_safe_json_value(item) for item in val]  # 返回逐项生成的列表。
    if isinstance(val, dict):  # 仅当条件成立时执行：isinstance 的结果。
        return {str(k): _safe_json_value(v) for k, v in val.items()}  # 返回逐项计算的映射。
    return str(val)  # 返回转换为字符串。


# 从字符串或标准内容块提取文本，兼容模型提供商的输出结构。
def extract_message_text(content: Any) -> str:  # 从字符串或标准内容块提取文本，兼容模型提供商的输出结构。
    """兼容字符串与结构化内容块列表，提取纯正文文本"""
    if isinstance(content, str):  # 仅当条件成立时执行：isinstance 的结果。
        return content  # 返回正文内容。
    if not isinstance(content, list):  # 仅当条件成立时执行：未满足isinstance 的结果。
        return str(content) if content is not None else ""  # 返回按条件选取的结果。

    parts: list[str] = []  # 设置parts并声明其类型。
    for item in content:  # 逐项处理正文内容中的 item。
        if isinstance(item, str):  # 仅当条件成立时执行：isinstance 的结果。
            parts.append(item)  # 把当前项追加到末尾。
        elif isinstance(item, dict) and item.get("type") == "text":  # 仅当条件成立时执行：isinstance 的结果且查找指定键并允许按默认值处理缺失等于「text」。
            parts.append(str(item.get("text", "")))  # 把当前项追加到末尾。
    return "".join(parts)  # 返回用指定分隔符拼接内容。


# 提取提供商的独立推理字段，交由事件或历史投影决定如何展示。
def extract_message_reasoning(msg: Any) -> str | None:  # 提取提供商的独立推理字段，交由事件或历史投影决定如何展示。
    """兼容不同 Provider 的思考字段（additional_kwargs.reasoning_content 与 content 思考块）"""
    additional = getattr(msg, "additional_kwargs", None)  # getattr 的结果，结果存入additional。
    if isinstance(additional, dict) and additional.get("reasoning_content"):  # 仅当条件成立时执行：isinstance 的结果且查找指定键并允许按默认值处理缺失。
        return str(additional["reasoning_content"])  # 返回转换为字符串。

    content = getattr(msg, "content", None)  # getattr 的结果，结果存入正文内容。
    if not isinstance(content, list):  # 仅当条件成立时执行：未满足isinstance 的结果。
        return None  # 返回空值。

    parts = [  # 设置parts。
        str(item.get("thinking") or item.get("reasoning") or item.get("text") or "")  # 附加这行文字到当前模板或固定值。
        for item in content  # 持续消费当前序列的元素。
        if isinstance(item, dict) and item.get("type") in ("thinking", "reasoning")  # 为当前结果应用过滤条件。
    ]  # 结束参数声明，进入函数体。
    joined = "".join(p for p in parts if p)  # 用指定分隔符拼接内容，结果存入joined。
    return joined or None  # 返回joined或空值。


# 为诊断接口重建消息摘要，不直接返回 LangGraph 对象。
def serialize_state_values(values: dict[str, Any]) -> dict[str, Any]:  # 为诊断接口重建消息摘要，不直接返回 LangGraph 对象。
    """将 LangGraph state.values 转为可安全 JSON 序列化的调试快照"""
    serialized: dict[str, Any] = {}  # 设置serialized并声明其类型。
    for key, val in values.items():  # 逐项处理items 的结果中的 有序元组。
        if key == "messages" and isinstance(val, list):  # 仅当条件成立时执行：key等于「messages」且isinstance 的结果。
            serialized[key] = [  # 设置serialized[key]。
                {  # 补充当前集合的这一项。
                    "type": getattr(m, "type", type(m).__name__),  # 将type加入当前映射。
                    "id": getattr(m, "id", None),  # 将id加入当前映射。
                    "internal": is_internal_message(m),  # 将internal加入当前映射。
                    "content": extract_message_text(getattr(m, "content", "")),  # 将正文内容加入当前映射。
                    "tool_calls": getattr(m, "tool_calls", None) or None,  # 将tool_calls加入当前映射。
                }  # 结束当前键值映射。
                for m in val  # 持续消费当前序列的元素。
            ]  # 结束参数声明，进入函数体。
        else:  # 处理前述条件未命中的分支。
            serialized[key] = _safe_json_value(val)  # _safe_json_value 的结果，结果存入serialized[key]。
    return serialized  # 返回serialized。
