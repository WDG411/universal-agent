from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
import time
from uuid import UUID

from app.core.logging import get_logger
from app.infra.llm import get_reranker, get_role_reranker
from app.infra.milvus import get_milvus_store

from .repository import ParentChunkRepository

logger = get_logger(__name__)


@dataclass(frozen=True, slots=True)
class RetrievedChunk:
    """父子混合检索的标准化输出切片"""

    parent_id: UUID
    kb_id: UUID
    doc_id: UUID
    file_name: str
    section_path: list[str]
    content: str
    score: float


def _build_milvus_filter(user_id: int, kb_ids: Sequence[UUID] | None) -> str:
    """构造多租户标量过滤表达式（user_id 强制隔离 + 可选 kb_ids 列表限定）"""
    expr = f"user_id == {int(user_id)}"
    if kb_ids:
        quoted = ", ".join(f'"{kb_id}"' for kb_id in kb_ids)
        expr = f"{expr} and kb_id in [{quoted}]"
    return expr


class HybridParentRetriever:
    """生产级混合检索器：Milvus 子块混合召回 -> Cross-Encoder 重排 -> PostgreSQL 启用态父块保序回表"""

    async def retrieve(
        self,
        *,
        user_id: int,
        query: str,
        kb_ids: Sequence[UUID] | None = None,
        top_k: int = 4,
        hybrid_bm25: bool | None = None,
        rerank_enabled: bool | None = None,
        rerank_model: str | None = None,
    ) -> list[RetrievedChunk]:
        started_at = time.perf_counter()
        safe_top_k = max(1, min(int(top_k), 20))

        # 当调用方未显式传入检索策略（如 Agent 工具调用）时，按挂载知识库的最新配置透传生效
        if hybrid_bm25 is None or rerank_enabled is None:
            kb_cfg = await ParentChunkRepository.fetch_kb_config_isolated(user_id, kb_ids)
            if kb_cfg:
                if hybrid_bm25 is None and isinstance(kb_cfg.get("hybrid_bm25"), bool):
                    hybrid_bm25 = kb_cfg["hybrid_bm25"]
                if rerank_enabled is None and isinstance(kb_cfg.get("rerank_enabled"), bool):
                    rerank_enabled = kb_cfg["rerank_enabled"]
                if rerank_model is None and isinstance(kb_cfg.get("rerank_model"), str) and kb_cfg["rerank_model"]:
                    rerank_model = kb_cfg["rerank_model"]
        use_hybrid = True if hybrid_bm25 is None else hybrid_bm25
        use_rerank = True if rerank_enabled is None else rerank_enabled

        expr = _build_milvus_filter(user_id, kb_ids)
        fetch_k = max(safe_top_k * 3, 12)

        # 1. Milvus 执行 Dense + 中文 BM25 双路混合检索（或纯稠密向量）
        candidates = await get_milvus_store().search(
            query=query,
            expr=expr,
            fetch_k=fetch_k,
            hybrid_bm25=use_hybrid,
        )
        if not candidates:
            logger.info("知识库检索无命中候选子块", user_id=user_id, query=query)
            return []

        scored_candidates: list[tuple[str, float]] = []

        # 2. 可选调用 Cross-Encoder 重排模型精排候选子块
        if use_rerank:
            reranker = (
                get_reranker(rerank_model)
                if rerank_model
                else get_role_reranker("rerank")
            )
            rerank_items = await reranker.rerank(
                query=query,
                documents=[doc.page_content for doc, _ in candidates],
                top_n=len(candidates),
            )
            for item in rerank_items:
                if 0 <= item.index < len(candidates):
                    doc, _ = candidates[item.index]
                    parent_raw = str(doc.metadata.get("parent_id") or "")
                    if parent_raw:
                        scored_candidates.append((parent_raw, item.relevance_score))
        else:
            for doc, score in candidates:
                parent_raw = str(doc.metadata.get("parent_id") or "")
                if parent_raw:
                    scored_candidates.append((parent_raw, float(score)))

        # 3. 按 parent_id 去重并保留排序与最高相关度得分
        parent_scores: dict[UUID, float] = {}
        for parent_raw, score in scored_candidates:
            try:
                pid = UUID(parent_raw)
            except ValueError:
                continue
            if pid not in parent_scores:
                parent_scores[pid] = score

        if not parent_scores:
            return []

        # 4. 从 PostgreSQL 回表取出处于 enabled=TRUE 的父块（关闭文档不触发向量重算即刻屏蔽）
        ordered_pids = list(parent_scores.keys())
        parents = await ParentChunkRepository.fetch_enabled_isolated(user_id, ordered_pids)
        parent_map = {p.id: p for p in parents}

        results: list[RetrievedChunk] = []
        for pid in ordered_pids:
            parent = parent_map.get(pid)
            if parent is None:
                continue
            results.append(
                RetrievedChunk(
                    parent_id=parent.id,
                    kb_id=parent.kb_id,
                    doc_id=parent.doc_id,
                    file_name=parent.file_name,
                    section_path=list(parent.section_path or []),
                    content=parent.content,
                    score=round(parent_scores[pid], 4),
                )
            )
            if len(results) >= safe_top_k:
                break

        logger.info(
            "知识库父子混合检索完成",
            user_id=user_id,
            kb_count=len(kb_ids or []),
            hybrid_bm25=use_hybrid,
            rerank_enabled=use_rerank,
            candidate_children=len(candidates),
            returned_parents=len(results),
            duration_ms=round((time.perf_counter() - started_at) * 1000, 1),
        )
        return results
