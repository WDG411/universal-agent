# 用一次结构化调用选择回复分支，并在需要时生成会话标题。

from langchain_core.messages import AIMessage, BaseMessage, HumanMessage, SystemMessage  # 识别或构造模型消息，并识别或构造用户消息。
from langgraph.runtime import Runtime  # 接收节点运行时注入的上下文。
from langgraph.types import Command  # 返回状态更新、图跳转或恢复指令。

from app.core.logging import get_logger  # 获取结构化日志器。
from app.infra.llm import get_chat_model, get_role_model  # 按内部名称解析显式指定的模型，并解析职责绑定的对话模型。

from .prompts import ROUTER_SYSTEM_PROMPT  # 引入 ROUTER_SYSTEM_PROMPT，供下文使用。
from .retrieval_policy import explicitly_requests_retrieval  # 判断用户是否明确要求检索。
from .schemas import ResponseBranch, RouteDecision  # 引入供本文件共用的 ResponseBranch、RouteDecision。
from .serialization import extract_message_text  # 规范化消息的可见文本。
from .state import AgentRuntimeContext, AgentState  # 引入供本文件共用的 AgentRuntimeContext、AgentState。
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

    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    async def _classify_intent(  # 一次性获得回复分流结果和可选的首轮标题。
        user_query: str,  # 提供当前轮的真实用户问题。
        previous_reply: str,  # 用上一轮简短回复帮助识别追问和指代。
        *,  # 后续参数只能按名称传入。
        needs_title: bool,  # 传入是否需要自动命名会话。
        model_name: str | None,  # 传入模型名称。
    ) -> RouteDecision:  # 使用RouteDecision作为当前表达式的输入。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            # 单轮覆盖显式指定客户端，默认使用目录中绑定到意图职责的模型。
            chat_model = (  # 优先使用本轮覆盖的路由模型。
                get_chat_model(model_name, with_fallback=False)  # 尊重显式选定的模型，由意图节点负责失败后的分流。
                if model_name else get_role_model("router", disable_streaming=True)  # 目录默认意图模型以完整的结构化决定返回。
            )  # 完成当前值的组装。
            model = chat_model.with_structured_output(RouteDecision)  # 按 RouteDecision 校验模型返回的分支与标题字段。
            prompt = (  # 组装模型识别本轮意图需要的最小信息。
                f"上一轮答复摘要：{previous_reply or '无'}\n"  # 提供追问需要的上下文。
                f"本轮需要标题：{'是' if needs_title else '否'}\n"  # 只在会话标题仍为默认值时请模型生成。
                f"本轮用户输入：{user_query}"  # 把最新用户消息作为本轮分类依据。
            )  # 完成当前值的组装。
            # 结构化决定仅供图控制使用，流式翻译器不会发布这些模型分片。
            decision = await model.ainvoke(  # 等待异步运行组件并等待结构化结果，结果存入结构化决定。
                [SystemMessage(content=ROUTER_SYSTEM_PROMPT), HumanMessage(content=prompt)],  # 提供正文内容。
                config={"tags": ["nostream"]},  # 提供执行配置。
            )  # 结束 model.ainvoke 的参数列表。
            if isinstance(decision, RouteDecision):  # 只采用通过结构化校验的意图结果。
                return decision  # 返回结构化决定。
        except Exception:  # 捕获Exception并进入恢复或响应处理。
            logger.warning("意图识别失败，进入正常分支", exc_info=True)  # 记录需要排查的情况。

        # 路由失败时仍可以直接进入具备问答和工具能力的分支。
        return RouteDecision(branch="normal", reason="意图模型暂不可用")  # 返回创建 RouteDecision 实例。

    async def __call__(  # 提供实例作为可调用组件的入口。
        self,  # 由 Python 传入当前实例。
        state: AgentState,  # 传入图状态。
        runtime: Runtime[AgentRuntimeContext],  # 传入LangGraph 运行时。
    ) -> Command[ResponseBranch]:  # 使用Command作为当前表达式的输入。
        messages = state.get("messages") or []  # 设置消息序列。
        context = runtime.context  # 设置运行上下文。
        needs_title = context.needs_title if context else False  # 未注入上下文时默认跳过命名。
        user_query = find_latest_user_query(messages)  # 取实际用户输入，排除上一轮审核反馈。
        decision = await self._classify_intent(  # 等待_classify_intent 的结果，结果存入结构化决定。
            user_query,  # 使用user_query作为当前表达式的输入。
            _previous_reply(messages),  # 使用消息序列作为当前表达式的输入。
            needs_title=needs_title,  # 提供是否需要自动命名会话。
            model_name=context.models.get("router") if context else None,  # 提供模型名称。
        )  # 结束 self._classify_intent 的参数列表。

        # 显式检索必须进入绑定全量工具的分支，即使模型判断有偏差。
        branch: ResponseBranch = "normal" if explicitly_requests_retrieval(user_query) else decision.branch  # 显式检索进入有工具的正常分支，普通请求按意图结果分支。
        title = ""  # 设置展示标题。
        if needs_title:  # 仅当条件成立时执行：是否需要自动命名会话。
            # 有效模型标题优先，缺失或异常时从本轮问题生成，无需再请求上游。
            title = _short_title(decision.title or "", 20) or _short_title(user_query, 16) or "新会话"  # 优先使用模型短标题，缺失时截取真实用户输入。

        logger.info("意图识别完成", branch=branch, reason=decision.reason)  # 记录关键运行进展。
        return Command(  # 返回创建 Command 实例。
            update={  # 为调用传入 update。
                "response_branch": branch,  # 记录当前分支，供审核失败后退回同一路径。
                "suggested_title": title,  # 将标题交给 SSE 适配器和会话服务持久化。
                # 首次进入回复分支前重置本轮审核状态。
                "revision_count": 0,  # 将当前回答的修订次数加入当前映射。
                "review_passed": False,  # 本轮候选回复尚未经过审核。
                "review_comment": "",  # 清理上一轮的审核结论。
                "review_feedback_msg_id": "",  # 清空上一轮的内部反馈引用。
            },  # 结束当前键值映射。
            goto=branch,  # 将执行权交给意图选中的回复分支。
        )  # 结束 Command 的参数列表。
