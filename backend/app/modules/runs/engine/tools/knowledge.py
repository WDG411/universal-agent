# 把通用 Agent 的检索意图转成经过授权的知识查找。返回内容给模型，引用快照给事件、历史和前端。

from typing import Annotated  # 引入 Annotated，供下文使用。
from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from langchain.tools import ToolRuntime, tool  # 引入供本文件共用的 ToolRuntime、tool。
from pydantic import Field  # 声明模型字段的校验和默认值。

from app.modules.runs.engine.schemas import KnowledgeSource  # 引入 KnowledgeSource，供下文使用。
from app.modules.runs.engine.state import AgentRuntimeContext  # 引入 AgentRuntimeContext，供下文使用。
from app.core.logging import get_logger  # 获取结构化日志器。

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。


# 使用当前用户、已挂载范围和各检索职责的覆盖模型调用注入的查找实现。
@tool(response_format="content_and_artifact")  # 由 tool 为下方定义注册运行行为。
async def search_knowledge_base(  # 声明异步 search_knowledge_base 入口，具体输入和返回值由签名约束。
    query: str,  # 传入检索查询。
    runtime: ToolRuntime[AgentRuntimeContext],  # 传入LangGraph 运行时。
    top_k: Annotated[int, Field(ge=1, le=20)] | None = None,  # 为调用传入 ge。
) -> tuple[str, list[dict]]:  # 使用str作为当前表达式的输入。
    """检索用户知识库中的文档片段（支持 Dense + 中文 BM25 混合召回、Cross-Encoder 重排与完整章节父块回表）。

    Args:
        query: 用于检索的查询词或完整问题。
        top_k: 可选的父块数量（1~20），省略时使用知识库配置。
    """
    ctx = runtime.context  # 设置ctx。
    if ctx is None:  # 仅当条件成立时执行：ctx指向空值。
        return "未能获取当前用户上下文，无法检索知识库。", []  # 返回有序元组。
    if ctx.knowledge_lookup is None:  # 仅当条件成立时执行：运行时注入的知识库查询能力指向空值。
        return "当前运行未配置知识库检索能力。", []  # 返回有序元组。

    kb_uuids = [UUID(kid) for kid in ctx.kb_ids if kid] if ctx.kb_ids else None  # 按当前条件为kb_uuids选择对应值。
    logger.info(  # 记录关键运行进展。
        "Agent 调用知识库检索工具",  # 提供当前调用所需的文本或标识。
        user_id=ctx.user_id,  # 提供账户 ID。
        query=query,  # 提供检索查询。
        kb_ids=[str(k) for k in kb_uuids] if kb_uuids else "all",  # 提供知识库 ID 列表。
        top_k=top_k,  # 提供最多返回的命中数。
    )  # 结束参数声明，进入函数体。

    chunks = await ctx.knowledge_lookup(  # 等待knowledge_lookup 的结果，结果存入chunks。
        user_id=ctx.user_id,  # 提供账户 ID。
        query=query,  # 提供检索查询。
        kb_ids=kb_uuids,  # 提供知识库 ID 列表。
        top_k=top_k,  # 提供最多返回的命中数。
        embedding_model=ctx.models.get("embedding"),  # 提供索引向量模型。
        rerank_model=ctx.models.get("rerank"),  # 提供重排模型。
        query_model=ctx.models.get("query_expansion"),  # 提供查询扩展模型。
    )  # 结束 ctx.knowledge_lookup 的参数列表。
    if not chunks:  # 仅当条件成立时执行：未满足chunks。
        return (  # 返回有序元组。
            f"未在当前启用的知识库中检索到与“{query}”相关的文档片段。"  # 为返回值组装当前分项。
            "请如实告知用户知识库暂无匹配资料，不要编造原文内容。"  # 提供当前调用所需的文本或标识。
        ), []  # 为返回值组装当前分项。

    # 召回块转换为稳定来源对象。模型引用和前端展示共享 parent_id。
    sources = [  # 设置命中片段的来源快照。
        KnowledgeSource(  # 使用KnowledgeSource作为当前表达式的输入。
            parent_id=str(chunk.parent_id),  # 提供父块 ID。
            kb_id=str(chunk.kb_id),  # 提供知识库 ID。
            doc_id=str(chunk.doc_id),  # 提供文档 ID。
            file_name=chunk.file_name,  # 提供用户原始文件名。
            section_path=chunk.section_path,  # 提供章节层级。
            content=chunk.content,  # 提供正文内容。
        )  # 结束 KnowledgeSource 的参数列表。
        for chunk in chunks  # 持续消费当前序列的元素。
    ]  # 结束参数声明，进入函数体。
    context = "\n\n---\n\n".join(source.model_context() for source in sources)  # 用指定分隔符拼接内容，结果存入运行上下文。
    return context, [source.model_dump() for source in sources]  # 返回有序元组。
