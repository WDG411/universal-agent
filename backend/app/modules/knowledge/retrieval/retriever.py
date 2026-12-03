# 检索主流程按配置选择查询扩展和混合召回，过滤不可用证据后融合父块并可选精排。

from __future__ import annotations  # 引入 annotations，供下文使用。

import asyncio  # 使用 Python 异步任务与事件循环。
from collections.abc import Sequence  # 引入 Sequence，供下文使用。
from math import isfinite  # 引入 isfinite，供下文使用。
import time  # 读取计时器或系统时钟。
from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from langchain_core.documents import Document  # 引入 Document，供下文使用。

from app.common.knowledge import RetrievedChunk  # 引入 RetrievedChunk，供下文使用。
from app.core.logging import get_logger  # 获取结构化日志器。
from app.infra.llm import ModelRegistry, get_reranker, get_role_reranker  # 引入供本文件共用的 get_reranker、get_role_reranker。
from app.modules.models.service import get_user_catalog
from app.infra.milvus import get_embedding_store  # 引入 get_embedding_store，供下文使用。

from .query_expansion import QueryStrategy, build_retrieval_queries  # 引入供本文件共用的 QueryStrategy、build_retrieval_queries。
from .ranking import Candidate, fuse_parent_rankings, rank_unique_parents  # 引入供本文件共用的 Candidate、fuse_parent_rankings、rank_unique_parents。
from .repository import ParentChunkRepository, RetrievedParent  # 引入供本文件共用的 ParentChunkRepository、RetrievedParent。

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。
_MAX_CANDIDATE_WINDOW = 120  # 设置_MAX_CANDIDATE_WINDOW。


# 以用户和挂载范围限制向量查询。父块回表时再一次检查权限和状态。
def _build_milvus_filter(user_id: int, kb_ids: Sequence[UUID] | None) -> str:  # 以用户和挂载范围限制向量查询。父块回表时再一次检查权限和状态。
    """构造多租户标量过滤表达式（user_id 强制隔离 + 可选 kb_ids 列表限定）"""
    expr = f"user_id == {int(user_id)}"  # 设置expr。
    if kb_ids:  # 仅当条件成立时执行：知识库 ID 列表。
        quoted = ", ".join(f'"{kb_id}"' for kb_id in kb_ids)  # 用指定分隔符拼接内容，结果存入quoted。
        expr = f"{expr} and kb_id in [{quoted}]"  # 设置expr。
    return expr  # 返回expr。


class HybridParentRetriever:  # 合并多路召回的父块证据并应用可选重排。
    """查询扩展 → 子块召回 → 父块资格过滤与融合 → 可选重排。"""

    # 解析有效配置，按嵌入模型拆分索引范围，收集候选并形成最终来源快照。
    async def retrieve(  # 解析有效配置，按嵌入模型拆分索引范围，收集候选并形成最终来源快照。
        self,  # 由 Python 传入当前实例。
        *,  # 后续参数只能按名称传入。
        user_id: int,  # 传入账户 ID。
        query: str,  # 传入检索查询。
        kb_ids: Sequence[UUID] | None = None,  # 传入知识库 ID 列表。
        top_k: int | None = None,  # 传入最多返回的命中数。
        hybrid_bm25: bool | None = None,  # 接收参数 hybrid_bm25，类型由签名约束。
        rerank_enabled: bool | None = None,  # 接收参数 rerank_enabled，类型由签名约束。
        rerank_model: str | None = None,  # 传入重排模型。
        query_strategy: QueryStrategy | None = None,  # 接收参数 query_strategy，类型由签名约束。
        query_model: str | None = None,  # 传入查询扩展模型。
        embedding_model: str | None = None,  # 传入索引向量模型。
    ) -> list[RetrievedChunk]:  # 使用list作为当前表达式的输入。
        started_at = time.perf_counter()  # perf_counter 的结果，结果存入started_at。
        query = query.strip()  # 清理边缘的字符，结果存入检索查询。
        if not query:  # 仅当条件成立时执行：未满足检索查询。
            return []  # 返回有序列表。

        indexes = [  # 设置indexes。
            index for index in await ParentChunkRepository.fetch_scoped_configs(user_id, kb_ids)  # 使用index作为当前表达式的输入。
            if embedding_model is None or index.embedding_model == embedding_model  # 为当前结果应用过滤条件。
        ]  # 结束参数声明，进入函数体。
        if not indexes:  # 仅当条件成立时执行：未满足indexes。
            return []  # 返回有序列表。
        # 同一个向量查询只适用于使用同一模型构建的索引，因此按模型归组后分别召回。
        scopes: dict[str, list[UUID]] = {}  # 设置scopes并声明其类型。
        for index in indexes:  # 逐项处理indexes中的 index。
            scopes.setdefault(index.embedding_model, []).append(index.kb_id)  # 把当前项追加到末尾。
        searches = [  # 设置searches。
            (model_name, _build_milvus_filter(user_id, scope))  # 使用scope作为当前表达式的输入。
            for model_name, scope in scopes.items()  # 持续消费当前序列的元素。
        ]  # 结束参数声明，进入函数体。
        # 以首个可检索知识库的配置作为本次检索的默认值，显式参数仍可覆盖各项策略。
        config = indexes[0].config  # 设置执行配置。
        configured_top_k = config.get("top_k")  # 查找指定键并允许按默认值处理缺失，结果存入configured_top_k。
        limit = top_k if top_k is not None else configured_top_k  # 按当前条件为limit选择对应值。
        limit = min(max(1, limit), 20) if type(limit) is int else 4  # 按当前条件为limit选择对应值。
        use_hybrid = config.get("hybrid_bm25") is not False if hybrid_bm25 is None else hybrid_bm25  # 按当前条件为use_hybrid选择对应值。
        use_rerank = config.get("rerank_enabled") is not False if rerank_enabled is None else rerank_enabled  # 按当前条件为use_rerank选择对应值。
        model = rerank_model or config.get("rerank_model")  # 设置模型客户端。
        strategy: QueryStrategy = (  # 设置strategy并声明其类型。
            "multi_query" if (query_strategy or config.get("query_strategy")) == "multi_query" else "single"  # 使用执行配置作为当前表达式的输入。
        )  # 结束参数声明，进入函数体。

        catalog = await get_user_catalog(user_id)
        queries = await build_retrieval_queries(query, strategy, user_id=user_id, model_name=query_model)  # 等待组装 retrieval_queries，结果存入queries。
        # 子块命中可能重复指向同一父块，预留候选供校验、聚合与重排。
        fetch_k = max(limit * 3, 12)  # max 的结果，结果存入fetch_k。
        hits = await self._search_indexes(catalog, queries, searches, fetch_k, use_hybrid)  # 等待_search_indexes 的结果，结果存入hits。
        # SQL 复核归属和文档可用状态，过滤已删除或尚未成功入库的向量命中。
        rankings, parents = await self._eligible_rankings(user_id, kb_ids, hits)  # 等待_eligible_rankings 的结果，结果存入(rankings, parents)。
        candidates = fuse_parent_rankings(rankings)  # fuse_parent_rankings 的结果，结果存入candidates。
        # 同一父块的多个子块或已停用文档可能挤满首轮候选；最多扩大一次窗口。
        if len(candidates) < limit and any(len(result) >= fetch_k for result in hits):  # 仅当条件成立时执行：统计元素数量小于limit且any 的结果。
            try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
                expanded_hits = await self._search_indexes(  # 等待_search_indexes 的结果，结果存入expanded_hits。
                    catalog, queries, searches, min(fetch_k * 2, _MAX_CANDIDATE_WINDOW), use_hybrid,  # 使用固定值明确本项参数。
                )  # 结束 self._search_indexes 的参数列表。
            except Exception:  # 捕获Exception并进入恢复或响应处理。
                logger.warning("扩大候选窗口失败，保留首轮召回结果", exc_info=True)  # 记录需要排查的情况。
            else:  # 处理前述条件未命中的分支。
                # 等待_eligible_rankings 的结果，结果存入(rankings, parents)。
                rankings, parents = await self._eligible_rankings(user_id, kb_ids, expanded_hits)
                candidates = fuse_parent_rankings(rankings)  # fuse_parent_rankings 的结果，结果存入candidates。

        # 使用原始用户问题对父块候选重排。查询改写扩展召回范围，但不会代替用户的问题。
        if use_rerank and len(candidates) > 1:  # 仅当条件成立时执行：use_rerank且统计元素数量大于1。
            # 等待_rerank 的结果，结果存入candidates。
            candidates = await self._rerank(user_id, query, candidates[:fetch_k], model if isinstance(model, str) else None)

        results = []  # 设置results。
        for candidate in candidates[:limit]:  # 逐项处理candidates中指定的项中的 candidate。
            parent = parents[candidate.parent_id]  # 设置parent。
            results.append(RetrievedChunk(  # 把当前项追加到末尾。
                parent_id=parent.id,  # 提供父块 ID。
                kb_id=parent.kb_id,  # 提供知识库 ID。
                doc_id=parent.doc_id,  # 提供文档 ID。
                file_name=parent.file_name,  # 提供用户原始文件名。
                section_path=list(parent.section_path or []),  # 提供章节层级。
                content=parent.content,  # 提供正文内容。
                score=round(candidate.score, 4),  # 提供相关性分数。
            ))  # 结束 RetrievedChunk 的参数列表。
        logger.info(  # 记录关键运行进展。
            "知识库检索完成",  # 提供当前调用所需的文本或标识。
            user_id=user_id,  # 提供账户 ID。
            kb_count=len(kb_ids or []),  # 为调用传入 kb_count。
            query_count=len(queries),  # 为调用传入 query_count。
            query_strategy=strategy,  # 为调用传入 query_strategy。
            hybrid_bm25=use_hybrid,  # 为调用传入 hybrid_bm25。
            rerank_enabled=use_rerank,  # 为调用传入 rerank_enabled。
            returned_parents=len(results),  # 为调用传入 returned_parents。
            duration_ms=round((time.perf_counter() - started_at) * 1000, 1),  # 为调用传入 duration_ms。
        )  # 结束参数声明，进入函数体。
        return results  # 返回results。

    # 分别访问各模型对应的集合，再把每组候选交给统一排名逻辑。
    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    async def _search_indexes(  # 声明异步 _search_indexes 入口，具体输入和返回值由签名约束。
        catalog: ModelRegistry, queries: list[str], searches: list[tuple[str, str]], fetch_k: int, hybrid_bm25: bool,  # 接收参数 fetch_k，类型由签名约束。
    ) -> list[list[tuple[Document, float]]]:  # 使用list作为当前表达式的输入。
        groups = await asyncio.gather(*(  # 等待gather 的结果，结果存入groups。
            HybridParentRetriever._search_queries(catalog, queries, model_name, expr, fetch_k, hybrid_bm25)  # 使用expr作为当前表达式的输入。
            for model_name, expr in searches  # 持续消费当前序列的元素。
        ), return_exceptions=True)  # 为调用传入 return_exceptions。
        hits = []  # 设置hits。
        failures = []  # 设置failures。
        for (model_name, _), group in zip(searches, groups, strict=True):  # 逐项处理zip 的结果中的 有序元组。
            if isinstance(group, Exception):  # 仅当条件成立时执行：isinstance 的结果。
                failures.append(group)  # 把当前项追加到末尾。
                logger.warning("知识库索引检索失败", embedding_model=model_name, error_type=type(group).__name__)  # 记录需要排查的情况。
            elif isinstance(group, BaseException):  # 仅当条件成立时执行：isinstance 的结果。
                raise group  # 抛出group，交由上层处理。
            else:  # 处理前述条件未命中的分支。
                hits.extend(group)  # 调用 extend 处理当前值。
        # 至少一组检索成功时保留该组结果。全部失败才抛出实际后端错误。
        if not hits and failures:  # 仅当条件成立时执行：未满足hits且failures。
            raise failures[0]  # 抛出failures中指定的项，交由上层处理。
        return hits  # 返回hits。

    # 同一集合并发执行原查询及改写，处理补充查询失败的回退。
    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    async def _search_queries(  # 声明异步 _search_queries 入口，具体输入和返回值由签名约束。
        catalog: ModelRegistry, queries: list[str], model_name: str, expr: str, fetch_k: int, hybrid_bm25: bool,  # 接收参数 expr，类型由签名约束。
    ) -> list[list[tuple[Document, float]]]:  # 使用list作为当前表达式的输入。
        store = await get_embedding_store(model_name, catalog=catalog)  # 等待读取 embedding_store，结果存入store。
        responses = await asyncio.gather(*(  # 等待gather 的结果，结果存入responses。
            store.search(query=query, expr=expr, fetch_k=fetch_k, hybrid_bm25=hybrid_bm25)  # 为调用传入 expr。
            for query in queries  # 持续消费当前序列的元素。
        ), return_exceptions=True)  # 为调用传入 return_exceptions。
        hits: list[list[tuple[Document, float]]] = []  # 设置hits并声明其类型。
        for index, response in enumerate(responses):  # 逐项处理enumerate 的结果中的 有序元组。
            if isinstance(response, BaseException):  # 仅当条件成立时执行：isinstance 的结果。
                if index == 0 or not isinstance(response, Exception):  # 仅当条件成立时执行：index等于0或未满足isinstance 的结果。
                    raise response  # 抛出HTTP 响应，交由上层处理。
                logger.warning("补充查询召回失败", error_type=type(response).__name__)  # 记录需要排查的情况。
            else:  # 处理前述条件未命中的分支。
                hits.append(response)  # 把当前项追加到末尾。
        return hits  # 返回hits。

    # 将子块命中映射到存在且可检索的父块，防止停用、越界或过期内容返回给模型。
    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    async def _eligible_rankings(  # 声明异步 _eligible_rankings 入口，具体输入和返回值由签名约束。
        user_id: int, kb_ids: Sequence[UUID] | None, hits: list[list[tuple[Document, float]]],  # 传入账户 ID。
    ) -> tuple[list[list[Candidate]], dict[UUID, RetrievedParent]]:  # 使用list作为当前表达式的输入。
        rankings = [rank_unique_parents(result) for result in hits]  # 设置rankings。
        parent_ids = list(dict.fromkeys(candidate.parent_id for ranking in rankings for candidate in ranking))  # 展开为列表，结果存入parent_ids。
        if not parent_ids:  # 仅当条件成立时执行：未满足parent_ids。
            return [], {}  # 返回有序元组。
        scope = set(kb_ids or [])  # 设置标志或创建去重集合，结果存入scope。
        parents = {  # 设置parents。
            parent.id: parent  # 使用parent作为当前表达式的输入。
            for parent in await ParentChunkRepository.fetch_enabled_isolated(user_id, parent_ids)  # 持续消费当前序列的元素。
            if not scope or parent.kb_id in scope  # 为当前结果应用过滤条件。
        }  # 结束参数声明，进入函数体。
        return [  # 返回有序元组。
            [candidate for candidate in ranking if candidate.parent_id in parents]  # 为返回值组装当前分项。
            for ranking in rankings  # 持续消费当前序列的元素。
        ], parents  # 为返回值组装当前分项。

    # 以原查询对候选摘录打分，精排异常时保留召回排序。
    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    async def _rerank(user_id: int, query: str, candidates: list[Candidate], model: str | None) -> list[Candidate]:  # 声明异步 _rerank 入口，具体输入和返回值由签名约束。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            reranker = get_reranker(model, user_id=user_id) if model else get_role_reranker("rerank", user_id=user_id)  # 按当前条件为reranker选择对应值。
            items = await reranker.rerank(  # 等待rerank 的结果，结果存入items。
                query=query, documents=[candidate.excerpt for candidate in candidates], top_n=len(candidates),  # 提供检索查询。
            )  # 结束 reranker.rerank 的参数列表。
        except Exception:  # 捕获Exception并进入恢复或响应处理。
            logger.warning("精排不可用，沿用召回排序", exc_info=True)  # 记录需要排查的情况。
            return candidates  # 返回candidates。

        ranked: dict[int, Candidate] = {}  # 设置ranked并声明其类型。
        for item in items:  # 逐项处理items中的 item。
            if 0 <= item.index < len(candidates) and isfinite(item.relevance_score):  # 仅当条件成立时执行：0最多为item的 index且小于统计元素数量且isfinite 的结果。
                candidate = candidates[item.index]  # 设置candidate。
                ranked.setdefault(item.index, Candidate(candidate.parent_id, candidate.excerpt, item.relevance_score))  # 用缺省值初始化映射键。
        return [*ranked.values(), *(candidate for index, candidate in enumerate(candidates) if index not in ranked)]  # 返回有序列表。
