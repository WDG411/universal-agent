"""文本精排客户端协议（Reranker Seam）与百炼 DashScope 原生 Cross-Encoder 实现。"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Protocol, runtime_checkable

import httpx

from app.core.logging import get_logger
from app.core.outbound_guard import create_safe_async_client

logger = get_logger(__name__)


@dataclass(frozen=True, slots=True)
class RerankItem:
    """单条重排打分结果，以输入候选位置为索引。"""

    index: int
    relevance_score: float


@runtime_checkable
class Reranker(Protocol):
    """文本精排客户端协议（External Seam）：屏蔽具体厂商重排实现。"""

    async def rerank(
        self,
        *,
        query: str,
        documents: list[str],
        top_n: int | None = None,
    ) -> list[RerankItem]: ...

    async def aclose(self) -> None: ...


def _resolve_dashscope_root(base_url: str) -> str:
    """将 OpenAI 兼容端点（.../compatible-mode/v1）还原为百炼原生服务根地址。"""
    cleaned = base_url.strip().rstrip("/")
    if cleaned.endswith("/compatible-mode/v1"):
        cleaned = cleaned.removesuffix("/compatible-mode/v1")
    return cleaned or "https://dashscope.aliyuncs.com"


class DashScopeReranker:
    """百炼原生 Cross-Encoder 文本重排客户端（如 gte-rerank-v2），实现 Reranker 协议。"""

    def __init__(self, *, model_name: str, api_key: str, base_url: str) -> None:
        if not model_name or not api_key:
            raise ValueError("初始化 DashScopeReranker 时必须显式提供 model_name 与 api_key")
        self.model_name = model_name
        self.api_key = api_key
        self.endpoint = f"{_resolve_dashscope_root(base_url)}/api/v1/services/rerank/text-rerank/text-rerank"
        self._client: httpx.AsyncClient | None = None

    def _get_client(self) -> httpx.AsyncClient:
        if self._client is None or self._client.is_closed:
            self._client = create_safe_async_client(timeout=20.0)
        return self._client

    async def aclose(self) -> None:
        if self._client is not None and not self._client.is_closed:
            await self._client.aclose()
        self._client = None

    async def rerank(
        self,
        *,
        query: str,
        documents: list[str],
        top_n: int | None = None,
    ) -> list[RerankItem]:
        """对候选文档列表执行 Cross-Encoder 相关性打分并按得分降序返回。"""
        if not documents:
            return []

        resolved_top_n = min(top_n or len(documents), len(documents))
        payload = {
            "model": self.model_name,
            "input": {"query": query, "documents": documents},
            "parameters": {"top_n": resolved_top_n, "return_documents": False},
        }
        headers = {"Authorization": f"Bearer {self.api_key}"}

        client = self._get_client()
        resp = await client.post(self.endpoint, headers=headers, json=payload)
        resp.raise_for_status()
        data = resp.json()

        raw_results = (data.get("output") or {}).get("results") or []
        items = [
            RerankItem(
                index=int(item["index"]),
                relevance_score=float(item["relevance_score"]),
            )
            for item in raw_results
        ]
        items.sort(key=lambda r: r.relevance_score, reverse=True)
        return items


__all__ = ["DashScopeReranker", "RerankItem", "Reranker"]
