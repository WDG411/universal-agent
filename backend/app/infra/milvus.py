from __future__ import annotations

import asyncio
from threading import Lock

from langchain_core.documents import Document
from langchain_milvus import BM25BuiltInFunction, Milvus
from pymilvus import DataType, Function, FunctionType

from app.core.config import settings
from app.core.logging import get_logger
from app.infra.llm import get_role_embedding

logger = get_logger(__name__)

_RRF_RANKER = Function(
    name="rrf_hybrid_ranker",
    input_field_names=[],
    function_type=FunctionType.RERANK,
    params={"reranker": "rrf", "k": 60},
)
_DENSE_ONLY_RANKER = Function(
    name="dense_only_ranker",
    input_field_names=[],
    function_type=FunctionType.RERANK,
    params={"reranker": "weighted", "weights": [1.0, 0.0]},
)


class MilvusChildStore:
    """Milvus 3.0 子向量库封装：支持 Dense + 中文 BM25 双路混合召回与标量多租户隔离"""

    def __init__(self, *, collection_name: str, uri: str, embedding_role: str) -> None:
        self.collection_name = collection_name
        self.uri = uri
        self._embedding_role = embedding_role
        self._lock = Lock()
        self._vector_store = self._build_vector_store()

    def _build_vector_store(self) -> Milvus:
        return Milvus(
            embedding_function=get_role_embedding(self._embedding_role),
            collection_name=self.collection_name,
            builtin_function=BM25BuiltInFunction(analyzer_params={"type": "chinese"}),
            vector_field=["dense", "sparse"],
            connection_args={"uri": self.uri},
            metadata_schema={
                "user_id": {"dtype": DataType.INT64},
                "kb_id": {"dtype": DataType.VARCHAR, "kwargs": {"max_length": 64}},
                "doc_id": {"dtype": DataType.VARCHAR, "kwargs": {"max_length": 64}},
                "parent_id": {"dtype": DataType.VARCHAR, "kwargs": {"max_length": 64}},
            },
            auto_id=True,
        )

    def _ensure_collection_bound_sync(self) -> bool:
        """多进程部署时若其他进程新建了 Collection，自动重新绑定客户端以避免永久空召回"""
        if not self._has_collection_sync():
            return False
        if self._vector_store.col is None:
            with self._lock:
                if self._vector_store.col is None:
                    old_store = self._vector_store
                    self._vector_store = self._build_vector_store()
                    try:
                        old_store.client.close()
                    except Exception:  # noqa: BLE001
                        pass
        return self._vector_store.col is not None

    def _has_collection_sync(self) -> bool:
        return bool(self._vector_store.client.has_collection(self.collection_name))

    def _add_documents_sync(self, documents: list[Document]) -> list[str | int]:
        if not documents:
            return []
        return list(self._vector_store.add_documents(documents))

    def _delete_by_expr_sync(self, expr: str) -> None:
        if not self._ensure_collection_bound_sync():
            return
        self._vector_store.delete(expr=expr)

    def _search_sync(
        self,
        *,
        query: str,
        expr: str,
        fetch_k: int,
        hybrid_bm25: bool,
    ) -> list[tuple[Document, float]]:
        if not self._ensure_collection_bound_sync():
            return []
        ranker = _RRF_RANKER if hybrid_bm25 else _DENSE_ONLY_RANKER
        return list(
            self._vector_store.similarity_search_with_score(
                query,
                k=fetch_k,
                fetch_k=fetch_k,
                expr=expr,
                reranker=ranker,
            )
        )

    async def add_documents(self, documents: list[Document]) -> list[str | int]:
        """异步写入切分后的子文档块（自动生成 Dense 向量与中文 BM25 Sparse 向量）"""
        return await asyncio.to_thread(self._add_documents_sync, documents)

    async def delete_by_expr(self, expr: str) -> None:
        """按标量过滤表达式安全删除对应子块（Collection 尚未创建时直接跳过）"""
        await asyncio.to_thread(self._delete_by_expr_sync, expr)

    async def search(
        self,
        *,
        query: str,
        expr: str,
        fetch_k: int,
        hybrid_bm25: bool = True,
    ) -> list[tuple[Document, float]]:
        """执行标量隔离 + 混合/稠密向量召回"""
        return await asyncio.to_thread(
            self._search_sync,
            query=query,
            expr=expr,
            fetch_k=fetch_k,
            hybrid_bm25=hybrid_bm25,
        )

    def close(self) -> None:
        self._vector_store.client.close()


_milvus_store: MilvusChildStore | None = None


def init_milvus_store() -> MilvusChildStore:
    """在应用 lifespan 启动期初始化全局 MilvusChildStore 实例"""
    global _milvus_store
    _milvus_store = MilvusChildStore(
        collection_name=settings.rag.milvus_collection,
        uri=settings.rag.milvus_uri,
        embedding_role="embedding",
    )
    logger.info(
        "Milvus 向量存储连接就绪",
        uri=settings.rag.milvus_uri,
        collection=settings.rag.milvus_collection,
        collection_exists=_milvus_store._has_collection_sync(),
    )
    return _milvus_store


def get_milvus_store() -> MilvusChildStore:
    """获取已初始化的 MilvusChildStore；离线脚本首次调用时按配置懒初始化一次"""
    if _milvus_store is None:
        return init_milvus_store()
    return _milvus_store


def close_milvus_store() -> None:
    """应用关闭时释放 Milvus 客户端连接"""
    global _milvus_store
    if _milvus_store is not None:
        _milvus_store.close()
        _milvus_store = None
        logger.info("Milvus 向量存储连接已关闭")
