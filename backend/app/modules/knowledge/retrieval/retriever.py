# 检索主流程按配置选择查询扩展和混合召回，过滤不可用证据后融合父块并可选精排。

from __future__ import annotations

import asyncio
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from math import isfinite
import time
from typing import Any
from uuid import UUID

from langchain_core.documents import Document

from app.common.knowledge import RetrievedChunk
from app.core.logging import get_logger
from app.infra.llm import ModelRegistry, get_reranker, get_role_reranker
from app.infra.milvus import get_embedding_store
from app.modules.models.service import get_user_catalog

from .query_expansion import QueryStrategy, build_retrieval_queries
from .ranking import Candidate, fuse_parent_rankings, rank_unique_parents
from .repository import ParentChunkRepository, RetrievedParent

logger = get_logger(__name__)
_MAX_CANDIDATE_WINDOW = 120


@dataclass(frozen=True, slots=True)
class _ResolvedRetrievalOptions:
    """合并知识库默认检索配置与单次显式覆盖参数后的有效策略。"""

    limit: int
    fetch_k: int
    hybrid_bm25: bool
    rerank_enabled: bool
    rerank_model: str | None
    query_strategy: QueryStrategy


# 以用户和挂载范围限制向量查询。父块回表时再一次检查权限和状态。
def _build_milvus_filter(user_id: int, kb_ids: Sequence[UUID] | None) -> str:
    """构造多租户标量过滤表达式（user_id 强制隔离 + 可选 kb_ids 列表限定）"""
    expr = f"user_id == {int(user_id)}"
    if kb_ids:
        quoted = ", ".join(f'"{kb_id}"' for kb_id in kb_ids)
        expr = f"{expr} and kb_id in [{quoted}]"
    return expr


def _resolve_options(
    config: Mapping[str, Any],
    *,
    top_k: int | None,
    hybrid_bm25: bool | None,
    rerank_enabled: bool | None,
    rerank_model: str | None,
    query_strategy: QueryStrategy | None,
) -> _ResolvedRetrievalOptions:
    """解析单次检索的有效参数，显式参数优先于知识库默认配置。"""
    raw_limit = top_k if top_k is not None else config.get("top_k")
    limit = min(max(1, raw_limit), 20) if type(raw_limit) is int else 4
    use_hybrid = config.get("hybrid_bm25") is not False if hybrid_bm25 is None else hybrid_bm25
    use_rerank = config.get("rerank_enabled") is not False if rerank_enabled is None else rerank_enabled
    raw_model = rerank_model or config.get("rerank_model")
    strategy: QueryStrategy = (
        "multi_query" if (query_strategy or config.get("query_strategy")) == "multi_query" else "single"
    )
    return _ResolvedRetrievalOptions(
        limit=limit,
        # 子块命中可能重复指向同一父块，预留候选供校验、聚合与重排。
        fetch_k=max(limit * 3, 12),
        hybrid_bm25=use_hybrid,
        rerank_enabled=use_rerank,
        rerank_model=raw_model if isinstance(raw_model, str) else None,
        query_strategy=strategy,
    )


def _group_model_searches(user_id: int, indexes: Sequence[Any]) -> list[tuple[str, str]]:
    """按向量模型归组知识库范围并生成对应的 Milvus 过滤表达式。"""
    scopes: dict[str, list[UUID]] = {}
    for index in indexes:
        scopes.setdefault(index.embedding_model, []).append(index.kb_id)
    return [
        (model_name, _build_milvus_filter(user_id, scope))
        for model_name, scope in scopes.items()
    ]


class HybridParentRetriever:
    """查询扩展 → 子块召回 → 父块资格过滤与融合 → 可选重排。"""

    # 解析有效配置，按嵌入模型拆分索引范围，收集候选并形成最终来源快照。
    async def retrieve(
        self,
        *,
        user_id: int,
        query: str,
        kb_ids: Sequence[UUID] | None = None,
        top_k: int | None = None,
        hybrid_bm25: bool | None = None,
        rerank_enabled: bool | None = None,
        rerank_model: str | None = None,
        query_strategy: QueryStrategy | None = None,
        query_model: str | None = None,
        embedding_model: str | None = None,
    ) -> list[RetrievedChunk]:
        started_at = time.perf_counter()
        query = query.strip()
        if not query:
            return []

        indexes = [
            index
            for index in await ParentChunkRepository.fetch_scoped_configs(user_id, kb_ids)
            if embedding_model is None or index.embedding_model == embedding_model
        ]
        if not indexes:
            return []

        catalog = await get_user_catalog(user_id)
        if not kb_ids:
            # 未显式挂载知识库时，自动跳过所绑向量模型已删除或停用的历史知识库，避免拖垮整轮对话。
            available_embeddings = set(catalog.list_embeddings())
            usable_indexes = [index for index in indexes if index.embedding_model in available_embeddings]
            if len(usable_indexes) < len(indexes):
                skipped = [
                    str(index.kb_id)
                    for index in indexes
                    if index.embedding_model not in available_embeddings
                ]
                logger.warning(
                    "全库检索跳过向量模型不可用的知识库",
                    user_id=user_id,
                    skipped_kb_ids=skipped,
                )
            indexes = usable_indexes
            if not indexes:
                return []

        searches = _group_model_searches(user_id, indexes)
        options = _resolve_options(
            indexes[0].config,
            top_k=top_k,
            hybrid_bm25=hybrid_bm25,
            rerank_enabled=rerank_enabled,
            rerank_model=rerank_model,
            query_strategy=query_strategy,
        )

        queries = await build_retrieval_queries(
            query, options.query_strategy, user_id=user_id, model_name=query_model,
        )
        candidates, parents = await self._recall_candidates(
            user_id=user_id,
            kb_ids=kb_ids,
            catalog=catalog,
            queries=queries,
            searches=searches,
            options=options,
        )

        # 使用原始用户问题对父块候选重排。查询改写扩展召回范围，但不会代替用户的问题。
        if options.rerank_enabled and len(candidates) > 1:
            candidates = await self._rerank(user_id, query, candidates[:options.fetch_k], options.rerank_model)

        results = [
            self._to_retrieved_chunk(parents[candidate.parent_id], candidate.score)
            for candidate in candidates[:options.limit]
        ]
        logger.info(
            "知识库检索完成",
            user_id=user_id,
            kb_count=len(kb_ids or []),
            query_count=len(queries),
            query_strategy=options.query_strategy,
            hybrid_bm25=options.hybrid_bm25,
            rerank_enabled=options.rerank_enabled,
            returned_parents=len(results),
            duration_ms=round((time.perf_counter() - started_at) * 1000, 1),
        )
        return results

    async def _recall_candidates(
        self,
        *,
        user_id: int,
        kb_ids: Sequence[UUID] | None,
        catalog: ModelRegistry,
        queries: list[str],
        searches: list[tuple[str, str]],
        options: _ResolvedRetrievalOptions,
    ) -> tuple[list[Candidate], dict[UUID, RetrievedParent]]:
        """执行首轮子块召回与父块融合；候选不足时最多扩大一次检索窗口。"""
        hits = await self._search_indexes(catalog, queries, searches, options.fetch_k, options.hybrid_bm25)
        rankings, parents = await self._eligible_rankings(user_id, kb_ids, hits)
        candidates = fuse_parent_rankings(rankings)

        if len(candidates) < options.limit and any(len(result) >= options.fetch_k for result in hits):
            try:
                expanded_hits = await self._search_indexes(
                    catalog,
                    queries,
                    searches,
                    min(options.fetch_k * 2, _MAX_CANDIDATE_WINDOW),
                    options.hybrid_bm25,
                )
            except Exception:
                logger.warning("扩大候选窗口失败，保留首轮召回结果", exc_info=True)
            else:
                rankings, parents = await self._eligible_rankings(user_id, kb_ids, expanded_hits)
                candidates = fuse_parent_rankings(rankings)
        return candidates, parents

    @staticmethod
    def _to_retrieved_chunk(parent: RetrievedParent, score: float) -> RetrievedChunk:
        return RetrievedChunk(
            parent_id=parent.id,
            kb_id=parent.kb_id,
            doc_id=parent.doc_id,
            file_name=parent.file_name,
            section_path=list(parent.section_path or []),
            content=parent.content,
            score=round(score, 4),
        )

    # 分别访问各模型对应的集合，再把每组候选交给统一排名逻辑。
    @staticmethod
    async def _search_indexes(
        catalog: ModelRegistry, queries: list[str], searches: list[tuple[str, str]], fetch_k: int, hybrid_bm25: bool,
    ) -> list[list[tuple[Document, float]]]:
        groups = await asyncio.gather(*(
            HybridParentRetriever._search_queries(catalog, queries, model_name, expr, fetch_k, hybrid_bm25)
            for model_name, expr in searches
        ), return_exceptions=True)
        hits = []
        failures = []
        for (model_name, _), group in zip(searches, groups, strict=True):
            if isinstance(group, Exception):
                failures.append(group)
                logger.warning("知识库索引检索失败", embedding_model=model_name, error_type=type(group).__name__)
            elif isinstance(group, BaseException):
                raise group
            else:
                hits.extend(group)
        # 至少一组检索成功时保留该组结果。全部失败才抛出实际后端错误。
        if not hits and failures:
            raise failures[0]
        return hits

    # 同一集合并发执行原查询及改写，处理补充查询失败的回退。
    @staticmethod
    async def _search_queries(
        catalog: ModelRegistry, queries: list[str], model_name: str, expr: str, fetch_k: int, hybrid_bm25: bool,
    ) -> list[list[tuple[Document, float]]]:
        store = await get_embedding_store(model_name, catalog=catalog)
        responses = await asyncio.gather(*(
            store.search(query=query, expr=expr, fetch_k=fetch_k, hybrid_bm25=hybrid_bm25)
            for query in queries
        ), return_exceptions=True)
        hits: list[list[tuple[Document, float]]] = []
        for index, response in enumerate(responses):
            if isinstance(response, BaseException):
                if index == 0 or not isinstance(response, Exception):
                    raise response
                logger.warning("补充查询召回失败", error_type=type(response).__name__)
            else:
                hits.append(response)
        return hits

    # 将子块命中映射到存在且可检索的父块，防止停用、越界或过期内容返回给模型。
    @staticmethod
    async def _eligible_rankings(
        user_id: int, kb_ids: Sequence[UUID] | None, hits: list[list[tuple[Document, float]]],
    ) -> tuple[list[list[Candidate]], dict[UUID, RetrievedParent]]:
        rankings = [rank_unique_parents(result) for result in hits]
        parent_ids = list(dict.fromkeys(candidate.parent_id for ranking in rankings for candidate in ranking))
        if not parent_ids:
            return [], {}
        scope = set(kb_ids or [])
        parents = {
            parent.id: parent
            for parent in await ParentChunkRepository.fetch_enabled_isolated(user_id, parent_ids)
            if not scope or parent.kb_id in scope
        }
        return [
            [candidate for candidate in ranking if candidate.parent_id in parents]
            for ranking in rankings
        ], parents

    # 以原查询对候选摘录打分，精排异常时保留召回排序。
    @staticmethod
    async def _rerank(user_id: int, query: str, candidates: list[Candidate], model: str | None) -> list[Candidate]:
        try:
            reranker = get_reranker(model, user_id=user_id) if model else get_role_reranker("rerank", user_id=user_id)
            items = await reranker.rerank(
                query=query, documents=[candidate.excerpt for candidate in candidates], top_n=len(candidates),
            )
        except Exception:
            logger.warning("精排不可用，沿用召回排序", exc_info=True)
            return candidates

        ranked: dict[int, Candidate] = {}
        for item in items:
            if 0 <= item.index < len(candidates) and isfinite(item.relevance_score):
                candidate = candidates[item.index]
                ranked.setdefault(item.index, Candidate(candidate.parent_id, candidate.excerpt, item.relevance_score))
        return [*ranked.values(), *(candidate for index, candidate in enumerate(candidates) if index not in ranked)]
