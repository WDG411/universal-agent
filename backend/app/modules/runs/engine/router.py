# 从意图策略接收判断，更新当轮状态并选择回复分支。

from langchain_core.messages import AIMessage, BaseMessage
from langgraph.runtime import Runtime  # 接收节点运行时注入的上下文。
from langgraph.types import Command  # 返回状态更新、图跳转或恢复指令。

from app.core.logging import get_logger  # 获取结构化日志器。

from .retrieval_policy import explicitly_requests_retrieval  # 判断用户是否明确要求检索。
from .schemas import ResponseBranch, RouteDecision  # 引入供本文件共用的 ResponseBranch、RouteDecision。
from .serialization import extract_message_text  # 规范化消息的可见文本。
from .state import AgentRuntimeContext, AgentState, ModelSelection
from .strategies import IntentStrategy
from .turn_timing import latest_user_message  # 提取最后一条真实用户消息。

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。


# 从后向前取真实用户输入，忽略审核节点补入的内部消息。
def find_latest_user_query(messages: list[BaseMessage]) -> str:  # 从后向前取真实用户输入，忽略审核节点补入的内部消息。
    message = latest_user_message(messages)  # 提取最后一条真实用户消息，结果存入消息正文。
    return extract_message_text(message.content) if message is not None else ""  # 返回按条件选取的结果。


# 只取上一轮最终答复的短摘要，供意图识别理解追问或指代。
def _previous_reply(messages: list[BaseMessage]) -> str:  # 只取上一轮最终答复的短摘要，供意图识别理解追问或指代。
    for message in reversed(messages[:-1]):  # 逐项处理从末尾向前遍历中的 消息正文。
        if isinstance(message, AIMessage) and not message.tool_calls:  # 仅当条件成立时执行：isinstance 的结果且未满足消息正文的 tool_calls。
            text = extract_message_text(message.content).strip()  # 清理边缘的字符，结果存入text。
            if text:  # 仅当条件成立时执行：text。
                return text[:300]  # 返回text中指定的项。
    return ""  # 返回空字符串。


# 压缩空白、移除边缘标点，使模型标题或用户输入都可直接显示在侧栏。
def _short_title(text: str, limit: int) -> str:  # 压缩空白、移除边缘标点，使模型标题或用户输入都可直接显示在侧栏。
    compact = " ".join(text.split())  # 用指定分隔符拼接内容，结果存入compact。
    return compact.strip("。！？!?.，,：:\"'“”‘’《》【】 ")[:limit].rstrip()  # 返回rstrip 的结果。


class IntentRouter:  # 选择闲聊或正常分支，并按需生成会话标题。
    """根据本轮意图在闲聊和正常回复中选择一个分支。"""

    def __init__(self, strategy: IntentStrategy) -> None:
        self._strategy = strategy

    async def __call__(  # 提供实例作为可调用组件的入口。
        self,  # 由 Python 传入当前实例。
        state: AgentState,  # 传入图状态。
        runtime: Runtime[AgentRuntimeContext],  # 传入LangGraph 运行时。
    ) -> Command[ResponseBranch]:  # 使用Command作为当前表达式的输入。
        messages = state.get("messages") or []  # 设置消息序列。
        context = runtime.context  # 设置运行上下文。
        needs_title = context.needs_title if context else False  # 未注入上下文时默认跳过命名。
        user_query = find_latest_user_query(messages)  # 取实际用户输入，排除上一轮内部消息。
        decision: RouteDecision | None
        try:
            extra_kwargs = (
                {"system_prompt": context.system_prompts["router"]}
                if context and "router" in context.system_prompts
                else {}
            )
            decision = await self._strategy(
                user_query,
                _previous_reply(messages),
                needs_title=needs_title,
                model=context.model_for("router") if context else ModelSelection(),
                **extra_kwargs,
            )
        except Exception:  # noqa: BLE001
            logger.warning("意图识别失败，进入正常分支", exc_info=True)
            decision = None
        if not isinstance(decision, RouteDecision):
            decision = RouteDecision(branch="normal", reason="意图模型暂不可用")

        # 显式检索必须进入绑定全量工具的分支，即使模型判断有偏差。
        branch: ResponseBranch = "normal" if explicitly_requests_retrieval(user_query) else decision.branch  # 显式检索进入有工具的正常分支，普通请求按意图结果分支。
        title = ""  # 设置展示标题。
        if needs_title:  # 仅当条件成立时执行：是否需要自动命名会话。
            # 有效模型标题优先，缺失或异常时从本轮问题生成，无需再请求上游。
            title = _short_title(decision.title or "", 20) or _short_title(user_query, 16) or "新会话"  # 优先使用模型短标题，缺失时截取真实用户输入。

        logger.info("意图识别完成", branch=branch, reason=decision.reason)  # 记录关键运行进展。
        return Command(  # 返回创建 Command 实例。
            update={  # 为调用传入 update。
                "response_branch": branch,  # 记录当前回复分支。
                "suggested_title": title,  # 将标题交给 SSE 适配器和会话服务持久化。
                # 首次进入回复分支前重置本轮审核状态。
                "revision_count": 0,  # 单次合规审核模式下固定为 0。
                "review_passed": False,  # 本轮候选回复尚未经过合规审核。
                "review_comment": "",  # 清理上一轮的审核结论。
                "review_violated_rules": [],  # 清理上一轮的违规规则列表。
                "review_feedback_msg_id": "",  # 清空上一轮的内部反馈引用。
            },  # 结束当前键值映射。
            goto=branch,  # 将执行权交给意图选中的回复分支。
        )  # 结束 Command 的参数列表。
