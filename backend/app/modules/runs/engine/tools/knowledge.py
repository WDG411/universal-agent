# 把通用 Agent 的检索意图转成经过授权的知识查找。返回内容给模型，引用快照给事件、历史和前端。

from typing import Annotated
from uuid import UUID

from langchain.tools import ToolRuntime, tool
from pydantic import Field

from app.core.logging import get_logger
from app.modules.runs.engine.schemas import KnowledgeSource
from app.modules.runs.engine.state import AgentRuntimeContext

logger = get_logger(__name__)


# 使用当前用户、已挂载范围和各检索职责的覆盖模型调用注入的查找实现。
@tool(response_format="content_and_artifact")
async def search_knowledge_base(
    query: str,
    runtime: ToolRuntime[AgentRuntimeContext],
    top_k: Annotated[int, Field(ge=1, le=20)] | None = None,
) -> tuple[str, list[dict]]:
    """检索用户已启用知识库中的文档片段（支持 Dense + 中文 BM25 混合召回、Cross-Encoder 重排与完整章节父块回表）。

    Args:
        query: 用于检索的查询词或完整问题。
        top_k: 可选的父块数量（1~20），省略时使用知识库配置。
    """
    ctx = runtime.context
    if ctx is None:
        return "未能获取当前用户上下文，无法检索知识库。", []
    if ctx.knowledge_lookup is None:
        return "当前运行未配置知识库检索能力。", []

    kb_uuids = [UUID(kid) for kid in ctx.kb_ids if kid]
    if not kb_uuids:
        return "本轮未启用任何知识库，不执行知识库检索，请直接回答用户问题。", []

    logger.info(
        "Agent 调用知识库检索工具",
        user_id=ctx.user_id,
        query=query,
        kb_ids=[str(k) for k in kb_uuids],
        top_k=top_k,
    )

    try:
        chunks = await ctx.knowledge_lookup(
            user_id=ctx.user_id,
            query=query,
            kb_ids=kb_uuids,
            top_k=top_k,
            embedding_model=ctx.models.get("embedding"),
            rerank_model=ctx.models.get("rerank"),
            query_model=ctx.models.get("query_expansion"),
        )
    except Exception as exc:  # noqa: BLE001
        logger.warning(
            "知识库检索工具调用失败，已降级返回说明给模型",
            user_id=ctx.user_id,
            query=query,
            kb_ids=[str(k) for k in kb_uuids],
            error_type=type(exc).__name__,
            error=str(exc),
        )
        return (
            f"知识库检索暂时不可用（{exc}）。"
            "请如实告知用户知识库检索未能执行，并在不依赖私有知识库的情况下尽量直接回答问题。"
        ), []

    if not chunks:
        return (
            f"未在当前启用的知识库中检索到与“{query}”相关的文档片段。"
            "请在回复中明确告知用户未在知识库中检索到相关信息，再视情况结合通用知识补充回答，不要编造原文内容。"
        ), []

    # 召回块转换为稳定来源对象。模型引用和前端展示共享 parent_id。
    sources = [
        KnowledgeSource(
            parent_id=str(chunk.parent_id),
            kb_id=str(chunk.kb_id),
            doc_id=str(chunk.doc_id),
            file_name=chunk.file_name,
            section_path=chunk.section_path,
            content=chunk.content,
        )
        for chunk in chunks
    ]
    context = "\n\n---\n\n".join(source.model_context() for source in sources)
    return context, [source.model_dump() for source in sources]
