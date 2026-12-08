# 语音专用编排图（voice_orchestrator）：
# - 砍掉串行意图路由节点（route_node），单跳直出，首字延迟直降 1~2 秒；
# - 注入语音口语化短句提示词（禁止 Markdown、列表、代码块与长篇大论），天然适配流式按句 TTS；
# - 禁用 HITL 弹窗与进度上报工具，仅在用户挂载知识库时按需启用静默 RAG 检索；
# - 与文字主图共享同一个 PostgreSQL Checkpointer 与 thread_id，语音与文字历史无缝衔接。

from __future__ import annotations

from langchain.agents import create_agent
from langchain.agents.middleware import ModelRequest, dynamic_prompt, wrap_model_call
from langgraph.checkpoint.base import BaseCheckpointSaver
from langgraph.constants import END, START
from langgraph.graph import StateGraph
from langgraph.graph.state import CompiledStateGraph

from app.modules.runs.engine.prompts.system import KNOWLEDGE_TOOL_POLICY
from app.modules.runs.engine.state import AgentRuntimeContext, AgentState, ModelSelection
from app.modules.runs.engine.strategies import ReplyModelStrategy, WorkflowStrategies
from app.modules.runs.engine.tools import search_knowledge_base

from .workflows import DeferredChatModel

VOICE_GRAPH_VERSION = "voice-orchestrator-1"

VOICE_SYSTEM_PROMPT = (
    "你正在与用户进行实时语音对话。请严格遵循以下口语播报规范：\n"
    "1. 使用自然、亲切、简洁的中文口语直接回答，像真人聊天一样，不要寒暄废话。\n"
    "2. 每句话尽量控制在 10 到 25 个字之间，用句号、问号或感叹号自然断句，方便实时语音合成。\n"
    "3. 严禁输出 Markdown 标题、加粗星号、项目符号列表、表格、链接或代码块；如需列举要点，用「第一、第二」或自然连贯的口语衔接。\n"
    "4. 除非用户明确要求详细展开，否则每次回答控制在 2 到 4 句话以内，重点突出。"
)


def _select_voice_model(reply_model: ReplyModelStrategy):
    @wrap_model_call
    async def select_model(request: ModelRequest[AgentRuntimeContext], handler):
        context = request.runtime.context
        has_kb = bool(context and context.kb_ids)
        role = "normal" if has_kb else "chitchat"
        selection = context.model_for(role) if context else ModelSelection()
        if not has_kb:
            return await handler(request.override(model=reply_model(role, selection), tools=[]))
        return await handler(request.override(model=reply_model(role, selection)))

    return select_model


@dynamic_prompt
def voice_prompt_for_request(request: ModelRequest[AgentRuntimeContext]) -> str:
    context = request.runtime.context
    base_prompt = context.prompt_for("voice", VOICE_SYSTEM_PROMPT) if context else VOICE_SYSTEM_PROMPT
    attached = len(context.kb_ids) if context else 0
    if attached > 0:
        scope = f"本轮已启用 {attached} 个知识库，仅在需要查证资料时静默检索，并用简洁口语总结回答。"
        return f"{base_prompt}\n\n{scope}\n{KNOWLEDGE_TOOL_POLICY}"
    return base_prompt


def build_voice_agent_workflow(reply_model: ReplyModelStrategy) -> CompiledStateGraph:
    """单跳语音回复子图：仅保留静默知识检索工具，禁用 HITL 与进度工具。"""
    return create_agent(
        model=DeferredChatModel(),
        tools=[search_knowledge_base],
        middleware=[voice_prompt_for_request, _select_voice_model(reply_model)],
        context_schema=AgentRuntimeContext,
        checkpointer=None,
        name="voice_agent",
    )


def build_voice_graph(
    checkpointer: BaseCheckpointSaver,
    *,
    strategies: WorkflowStrategies,
) -> CompiledStateGraph:
    """START → voice_agent → END（无 route_node 串行延迟，与文字主图共用同一 Checkpointer）。"""
    builder = StateGraph(AgentState, context_schema=AgentRuntimeContext)
    builder.add_node("voice_agent", build_voice_agent_workflow(strategies.reply_model))
    builder.add_edge(START, "voice_agent")
    builder.add_edge("voice_agent", END)
    return builder.compile(checkpointer=checkpointer)
