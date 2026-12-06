# 构建闲聊与正常回复分支。每次实际调用解析所选模型，只有正常分支绑定工具。

from uuid import uuid4

from langchain.agents import create_agent  # 引入 create_agent，供下文使用。
from langchain.agents.middleware import ModelRequest, dynamic_prompt, wrap_model_call  # 引入供本文件共用的 ModelRequest、dynamic_prompt、wrap_model_call。
from langchain_core.language_models import BaseChatModel  # 引入 BaseChatModel，供下文使用。
from langchain_core.messages import AIMessage, HumanMessage, ToolMessage
from langchain_core.outputs import ChatResult  # 引入 ChatResult，供下文使用。
from langgraph.graph.state import CompiledStateGraph  # 引入 CompiledStateGraph，供下文使用。

from app.modules.runs.engine.prompts import CHITCHAT_PROMPT, NORMAL_PROMPT  # 引入供本文件共用的 CHITCHAT_PROMPT、NORMAL_PROMPT。
# 引入供本文件共用的 KNOWLEDGE_TOOL_POLICY、PROGRESS_TOOL_POLICY。
from app.modules.runs.engine.prompts.system import KNOWLEDGE_TOOL_POLICY, PROGRESS_TOOL_POLICY
from app.modules.runs.engine.retrieval_policy import explicitly_requests_retrieval  # 判断用户是否明确要求检索。
from app.modules.runs.engine.schemas import ResponseBranch
from app.modules.runs.engine.serialization import extract_message_text, is_internal_message  # 规范化消息的可见文本。
from app.modules.runs.engine.state import AgentRuntimeContext, ModelSelection
from app.modules.runs.engine.strategies import ReplyModelStrategy
from app.modules.runs.engine.tools import get_default_tools, search_knowledge_base


class DeferredChatModel(BaseChatModel):  # 定义 DeferredChatModel 的数据结构与行为。
    """编图占位。模型仅在中间件接到实际请求后解析。"""

    @property  # 由 property 为下方定义注册运行行为。
    def _llm_type(self) -> str:  # 声明 _llm_type 入口，具体输入和返回值由签名约束。
        return "deferred"  # 返回「deferred」。

    def _generate(self, *args, **kwargs) -> ChatResult:  # 声明 _generate 入口，具体输入和返回值由签名约束。
        raise RuntimeError("对话模型尚未由运行中间件解析")  # 抛出创建 RuntimeError 实例，交由上层处理。


def _select_response_model(role: ResponseBranch, reply_model: ReplyModelStrategy):
    @wrap_model_call  # 由 wrap_model_call 为下方定义注册运行行为。
    async def select_model(request: ModelRequest[AgentRuntimeContext], handler):  # 声明异步 select_model 入口，具体输入和返回值由签名约束。
        context = request.runtime.context  # 设置运行上下文。
        selection = context.model_for(role) if context else ModelSelection()
        return await handler(request.override(model=reply_model(role, selection)))

    return select_model  # 返回select_model。


# 通过现有工具节点执行必做检索，沿用权限校验、事件翻译和引用记录。
@wrap_model_call  # 由 wrap_model_call 为下方定义注册运行行为。
async def honor_explicit_retrieval(request: ModelRequest[AgentRuntimeContext], handler):  # 声明异步 honor_explicit_retrieval 入口，具体输入和返回值由签名约束。
    for message in reversed(request.messages):
        if isinstance(message, ToolMessage) and message.name == search_knowledge_base.name:
            break
        if isinstance(message, HumanMessage) and not is_internal_message(message):
            query = extract_message_text(message.content)
            if explicitly_requests_retrieval(query):
                call_id = uuid4().hex
                return AIMessage(
                    id=f"required_retrieval_{call_id}",
                    content="",
                    tool_calls=[{"name": search_knowledge_base.name, "args": {"query": query}, "id": call_id}],
                )
            break
    return await handler(request)


# 闲聊分支每次请求动态读取控制台自定义提示词，未配置时回落默认提示词。
@dynamic_prompt  # 由 dynamic_prompt 为下方定义注册运行行为。
def chitchat_prompt_for_request(request: ModelRequest[AgentRuntimeContext]) -> str:  # 声明 chitchat_prompt_for_request 入口，具体输入和返回值由签名约束。
    context = request.runtime.context  # 设置运行上下文。
    return context.prompt_for("chitchat", CHITCHAT_PROMPT) if context else CHITCHAT_PROMPT


# 挂载知识库时限定范围，否则搜索当前用户拥有的全部可用知识库。
@dynamic_prompt  # 由 dynamic_prompt 为下方定义注册运行行为。
def normal_prompt_for_request(request: ModelRequest[AgentRuntimeContext]) -> str:  # 声明 normal_prompt_for_request 入口，具体输入和返回值由签名约束。
    context = request.runtime.context  # 设置运行上下文。
    base_prompt = context.prompt_for("normal", NORMAL_PROMPT) if context else NORMAL_PROMPT
    attached = len(context.kb_ids) if context else 0  # 按当前条件为attached选择对应值。
    scope = (  # 按当前条件为scope选择对应值。
        f"仅检索本轮挂载的 {attached} 个知识库。"  # 使用attached作为当前表达式的输入。
        if attached else "未挂载指定知识库，检索范围是当前用户拥有的全部可用知识库。"  # 为当前结果应用过滤条件。
    )  # 结束参数声明，进入函数体。
    return f"{base_prompt}\n\n{scope}\n{KNOWLEDGE_TOOL_POLICY}\n\n{PROGRESS_TOOL_POLICY}"  # 返回带运行值的文本。


def build_chitchat_workflow(reply_model: ReplyModelStrategy) -> CompiledStateGraph:
    # 纯闲聊只调用所选的闲聊模型，工具列表为空。
    return create_agent(  # 返回组装 agent。
        model=DeferredChatModel(),  # 提供模型客户端。
        tools=[],  # 提供可绑定的工具集合。
        middleware=[chitchat_prompt_for_request, _select_response_model("chitchat", reply_model)],
        context_schema=AgentRuntimeContext,  # 提供注入运行依赖的类型。
        checkpointer=None,  # 提供图检查点存储器。
        name="chitchat",  # 为调用传入 name。
    )  # 结束 create_agent 的参数列表。


def build_normal_workflow(reply_model: ReplyModelStrategy) -> CompiledStateGraph:
    # 完整工具集包括知识检索、人工确认与进度上报。
    return create_agent(  # 返回组装 agent。
        model=DeferredChatModel(),  # 提供模型客户端。
        tools=get_default_tools(),  # 提供可绑定的工具集合。
        middleware=[normal_prompt_for_request, honor_explicit_retrieval, _select_response_model("normal", reply_model)],
        context_schema=AgentRuntimeContext,  # 提供注入运行依赖的类型。
        checkpointer=None,  # 提供图检查点存储器。
        name="normal",  # 为调用传入 name。
    )  # 结束 create_agent 的参数列表。
