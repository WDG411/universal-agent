# 构建闲聊与正常回复分支。每次实际调用解析所选模型，仅在用户启用知识库时向正常分支注入 RAG 工具与检索策略。

from uuid import uuid4

from langchain.agents import create_agent
from langchain.agents.middleware import ModelRequest, dynamic_prompt, wrap_model_call
from langchain_core.language_models import BaseChatModel
from langchain_core.messages import AIMessage, HumanMessage, ToolMessage
from langchain_core.outputs import ChatResult
from langgraph.graph.state import CompiledStateGraph

from app.modules.runs.engine.prompts import CHITCHAT_PROMPT, NORMAL_PROMPT
from app.modules.runs.engine.prompts.system import KNOWLEDGE_TOOL_POLICY, PROGRESS_TOOL_POLICY
from app.modules.runs.engine.retrieval_policy import explicitly_requests_retrieval
from app.modules.runs.engine.schemas import ResponseBranch
from app.modules.runs.engine.serialization import extract_message_text, is_internal_message
from app.modules.runs.engine.state import AgentRuntimeContext, ModelSelection
from app.modules.runs.engine.strategies import ReplyModelStrategy
from app.modules.runs.engine.tools import get_default_tools, search_knowledge_base


class DeferredChatModel(BaseChatModel):
    """编图占位。模型仅在中间件接到实际请求后解析。"""

    @property
    def _llm_type(self) -> str:
        return "deferred"

    def _generate(self, *args, **kwargs) -> ChatResult:
        raise RuntimeError("对话模型尚未由运行中间件解析")


def _select_response_model(role: ResponseBranch, reply_model: ReplyModelStrategy):
    @wrap_model_call
    async def select_model(request: ModelRequest[AgentRuntimeContext], handler):
        context = request.runtime.context
        selection = context.model_for(role) if context else ModelSelection()
        has_kb = bool(context and context.kb_ids)
        if role == "normal" and not has_kb:
            # 未启用知识库时动态剥离 RAG 检索工具，避免模型误触发检索。
            filtered_tools = [
                tool for tool in request.tools
                if getattr(tool, "name", None) != search_knowledge_base.name
            ]
            return await handler(request.override(model=reply_model(role, selection), tools=filtered_tools))
        return await handler(request.override(model=reply_model(role, selection)))

    return select_model


# 仅当本轮已启用知识库时，对显式检索请求通过现有工具节点执行必做检索。
@wrap_model_call
async def honor_explicit_retrieval(request: ModelRequest[AgentRuntimeContext], handler):
    context = request.runtime.context
    if not context or not context.kb_ids:
        return await handler(request)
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
@dynamic_prompt
def chitchat_prompt_for_request(request: ModelRequest[AgentRuntimeContext]) -> str:
    context = request.runtime.context
    return context.prompt_for("chitchat", CHITCHAT_PROMPT) if context else CHITCHAT_PROMPT


# 仅当用户启用知识库时注入知识库范围与检索规则；未启用时不注入任何 RAG 提示，避免无故提及知识库。
@dynamic_prompt
def normal_prompt_for_request(request: ModelRequest[AgentRuntimeContext]) -> str:
    context = request.runtime.context
    base_prompt = context.prompt_for("normal", NORMAL_PROMPT) if context else NORMAL_PROMPT
    attached = len(context.kb_ids) if context else 0
    if attached > 0:
        scope = f"本轮已启用 {attached} 个知识库，仅检索已启用的知识库范围。"
        return f"{base_prompt}\n\n{scope}\n{KNOWLEDGE_TOOL_POLICY}\n\n{PROGRESS_TOOL_POLICY}"
    return f"{base_prompt}\n\n{PROGRESS_TOOL_POLICY}"


def build_chitchat_workflow(reply_model: ReplyModelStrategy) -> CompiledStateGraph:
    # 纯闲聊只调用所选的闲聊模型，工具列表为空。
    return create_agent(
        model=DeferredChatModel(),
        tools=[],
        middleware=[chitchat_prompt_for_request, _select_response_model("chitchat", reply_model)],
        context_schema=AgentRuntimeContext,
        checkpointer=None,
        name="chitchat",
    )


def build_normal_workflow(reply_model: ReplyModelStrategy) -> CompiledStateGraph:
    # 完整工具集包括知识检索、人工确认与进度上报；知识检索工具由中间件按本轮是否启用知识库动态裁剪。
    return create_agent(
        model=DeferredChatModel(),
        tools=get_default_tools(),
        middleware=[normal_prompt_for_request, honor_explicit_retrieval, _select_response_model("normal", reply_model)],
        context_schema=AgentRuntimeContext,
        checkpointer=None,
        name="normal",
    )
