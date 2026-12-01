# 创建任务、知识库和闲聊工作流。共享模型选择和显式检索中间件，保留不同场景的提示词。

from langchain.agents import create_agent
from langchain.agents.middleware import ModelRequest, dynamic_prompt, wrap_model_call
from langchain_core.messages import AIMessage, HumanMessage, ToolMessage
from langgraph.graph.state import CompiledStateGraph

from app.modules.runs.engine.prompts import (
    CHITCHAT_WORKFLOW_PROMPT,
    KNOWLEDGE_WORKFLOW_PROMPT,
    TASK_WORKFLOW_PROMPT,
)
from app.modules.runs.engine.prompts.system import KNOWLEDGE_TOOL_POLICY, PROGRESS_TOOL_POLICY
from app.modules.runs.engine.retrieval_policy import explicitly_requests_retrieval
from app.modules.runs.engine.serialization import extract_message_text, is_internal_message
from app.modules.runs.engine.state import AgentRuntimeContext, AgentState
from app.modules.runs.engine.tools import get_default_tools
from app.infra.llm import get_chat_model, get_role_model


# 只给当前模型请求应用覆盖值。注册表中的角色默认值继续供其他会话复用。
@wrap_model_call
async def use_selected_chat_model(request: ModelRequest[AgentRuntimeContext], handler):
    context = request.runtime.context
    model_name = context.models.get("default_chat") if context else None
    if model_name:
        request = request.override(model=get_chat_model(model_name, with_fallback=False))
    return await handler(request)


# 显式检索要求尚未满足时优先调用检索工具；一旦本轮已有检索结果，恢复模型的正常工具选择。
@wrap_model_call
async def honor_explicit_retrieval(request: ModelRequest[AgentRuntimeContext], handler):
    for message in reversed(request.messages):
        if isinstance(message, ToolMessage) and message.name == "search_knowledge_base":
            break
        if isinstance(message, HumanMessage) and not is_internal_message(message):
            if explicitly_requests_retrieval(extract_message_text(message.content)):
                request = request.override(tool_choice="search_knowledge_base")
            break
    return await handler(request)


# 任务与资料问答共用工具集合和中间件。通过不同的系统提示词表达各自的侧重点。
def _build_tool_workflow(prompt: str, name: str) -> CompiledStateGraph:
    # 根据当轮挂载动态描述检索范围和进度工具使用约定。
    @dynamic_prompt
    def prompt_for_request(request: ModelRequest[AgentRuntimeContext]) -> str:
        context = request.runtime.context
        attached = len(context.kb_ids) if context else 0
        scope = f"仅检索本轮挂载的 {attached} 个知识库。" if attached else "未挂载指定知识库，检索范围是当前用户拥有的全部可用知识库。"
        return f"{prompt}\n\n{scope}\n{KNOWLEDGE_TOOL_POLICY}\n\n{PROGRESS_TOOL_POLICY}"

    return create_agent(
        model=get_role_model("default_chat"),
        tools=get_default_tools(),
        middleware=[prompt_for_request, use_selected_chat_model, honor_explicit_retrieval],
        context_schema=AgentRuntimeContext,
        checkpointer=None,
        name=name,
    )


# 通用任务入口，适用于计算、工具调用和一般问答。
def build_task_workflow() -> CompiledStateGraph:
    return _build_tool_workflow(TASK_WORKFLOW_PROMPT, "task_agent")


# 面向资料问答的入口，强调基于检索结果回答和提供来源。
def build_knowledge_workflow() -> CompiledStateGraph:
    return _build_tool_workflow(KNOWLEDGE_WORKFLOW_PROMPT, "knowledge_agent")


# 闲聊分支保留模型覆盖能力，工具依赖集中在需要工具的分支。
def build_chitchat_workflow() -> CompiledStateGraph:
    """子工作流：边界内日常寒暄闲聊（纯 LLM 轻量回复，不挂载外部工具）"""
    return create_agent(
        model=get_role_model("default_chat"),
        tools=[],
        system_prompt=CHITCHAT_WORKFLOW_PROMPT,
        middleware=[use_selected_chat_model],
        context_schema=AgentRuntimeContext,
        checkpointer=None,
        name="chitchat",
    )


# 意图不明确时提供固定反馈，避免无意义的模型和工具调用。
def fallback_node(_state: AgentState) -> dict[str, list[AIMessage]]:
    """兜底节点：当用户输入无法识别有效意图时提示补充信息"""
    return {
        "messages": [
            AIMessage(
                content="暂时没能理解你的具体诉求，请补充你想咨询的问题、待执行的任务或需要检索的文档内容。"
            )
        ]
    }
