from typing import Annotated
from uuid import UUID

from langchain.tools import ToolRuntime, tool
from pydantic import Field

from app.agents.schemas import KnowledgeSource
from app.agents.state import AgentRuntimeContext
from app.core.logging import get_logger
from app.rag import HybridParentRetriever

logger = get_logger(__name__)


@tool(response_format="content_and_artifact")
async def search_knowledge_base(
    query: str,
    runtime: ToolRuntime[AgentRuntimeContext],
    top_k: Annotated[int, Field(ge=1, le=20)] | None = None,
) -> tuple[str, list[dict]]:
    """检索用户知识库中的文档片段（支持 Dense + 中文 BM25 混合召回、Cross-Encoder 重排与完整章节父块回表）。

    Args:
        query: 用于检索的查询词或完整问题。
        top_k: 可选的父块数量（1~20），省略时使用知识库配置。
    """
    ctx = runtime.context
    if ctx is None:
        return "未能获取当前用户上下文，无法检索知识库。", []

    kb_uuids = [UUID(kid) for kid in ctx.kb_ids if kid] if ctx.kb_ids else None
    logger.info(
        "Agent 调用知识库检索工具",
        user_id=ctx.user_id,
        query=query,
        kb_ids=[str(k) for k in kb_uuids] if kb_uuids else "all",
        top_k=top_k,
    )

    chunks = await HybridParentRetriever().retrieve(
        user_id=ctx.user_id,
        query=query,
        kb_ids=kb_uuids,
        top_k=top_k,
        embedding_model=ctx.models.get("embedding"),
        rerank_model=ctx.models.get("rerank"),
        query_model=ctx.models.get("query_expansion"),
    )
    if not chunks:
        return (
            f"未在当前启用的知识库中检索到与“{query}”相关的文档片段。"
            "请如实告知用户知识库暂无匹配资料，不要编造原文内容。"
        ), []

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
