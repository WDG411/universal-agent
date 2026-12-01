# 根据检索策略保留原问题，可选用模型生成改写或子问题。原查询始终作为回退。

import asyncio
from typing import Literal

from langchain_core.messages import HumanMessage, SystemMessage
from pydantic import BaseModel, Field

from app.core.logging import get_logger
from app.infra.llm import get_chat_model, get_role_model
from app.infra.llm.roles import structured_chat_role

QueryStrategy = Literal["single", "multi_query"]
logger = get_logger(__name__)
_MAX_VARIANTS = 2
_MAX_QUERY_LENGTH = 2000
_EXPANSION_TIMEOUT_SECONDS = 3
_PROMPT = (
    "为知识库检索生成最多两条补充查询。简单问题可补充术语或缩写的等价表达，"
    "复合问题可拆成独立子问题。保留专有名词、否定条件和范围约束。"
    "仅输出查询，不回答问题，不引入原问题没有的事实；没有有价值的补充时返回空数组。"
)


class QueryExpansion(BaseModel):
    queries: list[str] = Field(description="最多两条检索改写或子问题")


# 限制模型等待时间、查询条数和字符数。清除空项与重复项，同时保留原始查询在首位。
async def build_retrieval_queries(
    query: str, strategy: QueryStrategy, *, model_name: str | None = None,
) -> list[str]:
    queries = [query]
    if strategy == "single":
        return queries

    try:
        async with asyncio.timeout(_EXPANSION_TIMEOUT_SECONDS):
            model = (
                get_chat_model(model_name, with_fallback=False)
                if model_name else get_role_model(structured_chat_role("query_expansion"), disable_streaming=True)
            ).with_structured_output(QueryExpansion)
            result = await model.ainvoke(
                [SystemMessage(content=_PROMPT), HumanMessage(content=query)],
                config={"tags": ["nostream"]},
            )
    except Exception:
        logger.warning("查询扩展失败，继续检索原始查询", exc_info=True)
        return queries

    if not isinstance(result, QueryExpansion):
        return queries

    seen = {" ".join(query.split()).casefold()}
    for variant in result.queries:
        normalized = " ".join(variant.split())
        key = normalized.casefold()
        if not key or key in seen or len(normalized) > _MAX_QUERY_LENGTH:
            continue
        queries.append(normalized)
        seen.add(key)
        if len(queries) == _MAX_VARIANTS + 1:
            break
    return queries
