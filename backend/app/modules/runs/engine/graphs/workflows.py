# 构建闲聊与正常回复分支。每次实际调用解析所选模型，只有正常分支绑定工具。

from typing import Literal  # 引入 Literal，供下文使用。

from langchain.agents import create_agent  # 引入 create_agent，供下文使用。
from langchain.agents.middleware import ModelRequest, dynamic_prompt, wrap_model_call  # 引入供本文件共用的 ModelRequest、dynamic_prompt、wrap_model_call。
from langchain_core.language_models import BaseChatModel  # 引入 BaseChatModel，供下文使用。
from langchain_core.messages import HumanMessage, ToolMessage  # 识别或构造用户消息，并识别或构造工具执行结果。
from langchain_core.outputs import ChatResult  # 引入 ChatResult，供下文使用。
from langgraph.graph.state import CompiledStateGraph  # 引入 CompiledStateGraph，供下文使用。

from app.modules.runs.engine.prompts import CHITCHAT_PROMPT, NORMAL_PROMPT  # 引入供本文件共用的 CHITCHAT_PROMPT、NORMAL_PROMPT。
# 引入供本文件共用的 KNOWLEDGE_TOOL_POLICY、PROGRESS_TOOL_POLICY。
from app.modules.runs.engine.prompts.system import KNOWLEDGE_TOOL_POLICY, PROGRESS_TOOL_POLICY
from app.modules.runs.engine.retrieval_policy import explicitly_requests_retrieval  # 判断用户是否明确要求检索。
from app.modules.runs.engine.serialization import extract_message_text, is_internal_message  # 规范化消息的可见文本。
from app.modules.runs.engine.state import AgentRuntimeContext  # 引入 AgentRuntimeContext，供下文使用。
from app.modules.runs.engine.tools import get_default_tools  # 取得正常回复分支的工具集。
from app.infra.llm import get_chat_model, get_role_model  # 按内部名称解析显式指定的模型，并解析职责绑定的对话模型。


class DeferredChatModel(BaseChatModel):  # 定义 DeferredChatModel 的数据结构与行为。
    """编图占位。模型仅在中间件接到实际请求后解析。"""

    @property  # 由 property 为下方定义注册运行行为。
    def _llm_type(self) -> str:  # 声明 _llm_type 入口，具体输入和返回值由签名约束。
        return "deferred"  # 返回「deferred」。

    def _generate(self, *args, **kwargs) -> ChatResult:  # 声明 _generate 入口，具体输入和返回值由签名约束。
        raise RuntimeError("对话模型尚未由运行中间件解析")  # 抛出创建 RuntimeError 实例，交由上层处理。


# 设置修改后下一次模型调用读取对应职责，已编译的图无需重建。
def _select_response_model(role: Literal["chitchat", "normal"]):  # 设置修改后下一次模型调用读取对应职责，已编译的图无需重建。
    @wrap_model_call  # 由 wrap_model_call 为下方定义注册运行行为。
    async def select_model(request: ModelRequest[AgentRuntimeContext], handler):  # 声明异步 select_model 入口，具体输入和返回值由签名约束。
        context = request.runtime.context  # 设置运行上下文。
        model_name = context.models.get(role) if context else None  # 按当前条件为模型名称选择对应值。
        model = get_chat_model(model_name, with_fallback=False) if model_name else get_role_model(role)  # 按当前条件为模型客户端选择对应值。
        return await handler(request.override(model=model))  # 返回等待handler 的结果。

    return select_model  # 返回select_model。


# 显式检索要求尚未满足时优先调用检索工具；一旦本轮已有检索结果，恢复模型的正常工具选择。
@wrap_model_call  # 由 wrap_model_call 为下方定义注册运行行为。
async def honor_explicit_retrieval(request: ModelRequest[AgentRuntimeContext], handler):  # 声明异步 honor_explicit_retrieval 入口，具体输入和返回值由签名约束。
    for message in reversed(request.messages):  # 逐项处理从末尾向前遍历中的 消息正文。
        # 仅当条件成立时执行：isinstance 的结果且消息正文的 name等于「search_knowledge_base」。
        if isinstance(message, ToolMessage) and message.name == "search_knowledge_base":
            break  # 已取得所需结果，结束当前循环。
        if isinstance(message, HumanMessage) and not is_internal_message(message):  # 仅当条件成立时执行：isinstance 的结果且未满足is_internal_message 的结果。
            if explicitly_requests_retrieval(extract_message_text(message.content)):  # 仅当条件成立时执行：判断用户是否明确要求检索。
                request = request.override(tool_choice="search_knowledge_base")  # override 的结果，结果存入当前请求。
            break  # 已取得所需结果，结束当前循环。
    return await handler(request)  # 返回等待handler 的结果。


# 挂载知识库时限定范围，否则搜索当前用户拥有的全部可用知识库。
@dynamic_prompt  # 由 dynamic_prompt 为下方定义注册运行行为。
def normal_prompt_for_request(request: ModelRequest[AgentRuntimeContext]) -> str:  # 声明 normal_prompt_for_request 入口，具体输入和返回值由签名约束。
    context = request.runtime.context  # 设置运行上下文。
    attached = len(context.kb_ids) if context else 0  # 按当前条件为attached选择对应值。
    scope = (  # 按当前条件为scope选择对应值。
        f"仅检索本轮挂载的 {attached} 个知识库。"  # 使用attached作为当前表达式的输入。
        if attached else "未挂载指定知识库，检索范围是当前用户拥有的全部可用知识库。"  # 为当前结果应用过滤条件。
    )  # 结束参数声明，进入函数体。
    return f"{NORMAL_PROMPT}\n\n{scope}\n{KNOWLEDGE_TOOL_POLICY}\n\n{PROGRESS_TOOL_POLICY}"  # 返回带运行值的文本。


def build_chitchat_workflow() -> CompiledStateGraph:  # 构建无工具的闲聊分支。
    # 纯闲聊只调用所选的闲聊模型，工具列表为空。
    return create_agent(  # 返回组装 agent。
        model=DeferredChatModel(),  # 提供模型客户端。
        tools=[],  # 提供可绑定的工具集合。
        system_prompt=CHITCHAT_PROMPT,  # 提供模型系统提示词。
        middleware=[_select_response_model("chitchat")],  # 提供每次模型调用执行的中间件。
        context_schema=AgentRuntimeContext,  # 提供注入运行依赖的类型。
        checkpointer=None,  # 提供图检查点存储器。
        name="chitchat",  # 为调用传入 name。
    )  # 结束 create_agent 的参数列表。


def build_normal_workflow() -> CompiledStateGraph:  # 构建完整工具分支。
    # 完整工具集包括知识检索、人工确认、进度上报以及时间和计算。
    return create_agent(  # 返回组装 agent。
        model=DeferredChatModel(),  # 提供模型客户端。
        tools=get_default_tools(),  # 提供可绑定的工具集合。
        middleware=[normal_prompt_for_request, _select_response_model("normal"), honor_explicit_retrieval],  # 提供每次模型调用执行的中间件。
        context_schema=AgentRuntimeContext,  # 提供注入运行依赖的类型。
        checkpointer=None,  # 提供图检查点存储器。
        name="normal",  # 为调用传入 name。
    )  # 结束 create_agent 的参数列表。
