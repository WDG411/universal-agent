from __future__ import annotations

import asyncio
from hashlib import sha256
from threading import Lock

from langchain_core.documents import Document
from langchain_milvus import BM25BuiltInFunction, Milvus
from pymilvus import DataType, Function, FunctionType

from app.core.config import settings
from app.core.logging import get_logger
from app.infra.llm import get_embedding_model
from app.infra.llm.roles import legacy_embedding_model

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

    def __init__(self, *, collection_name: str, uri: str, embedding_model: str) -> None:
        self.collection_name = collection_name
        self.uri = uri
        self._embedding_model = embedding_model
        self._lock = Lock()
        self._vector_store = self._build_vector_store()

    def _build_vector_store(self) -> Milvus:
        return Milvus(
            embedding_function=get_embedding_model(self._embedding_model),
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


_stores: dict[str, MilvusChildStore] = {}
_stores_lock = Lock()


def _get_model_store(model_name: str) -> MilvusChildStore:
    with _stores_lock:
        store = _stores.get(model_name)
        if store is None:
            collection = settings.rag.milvus_collection
            if model_name != legacy_embedding_model():
                suffix = sha256(f"{collection}/{model_name}".encode()).hexdigest()[:24]
                collection = f"{collection[:230]}_{suffix}"
            store = MilvusChildStore(
                collection_name=collection,
                uri=settings.rag.milvus_uri,
                embedding_model=model_name,
            )
            _stores[model_name] = store
        return store


def init_milvus_store() -> MilvusChildStore:
    """启动时连接旧集合，按需初始化其他模型的集合。"""
    store = _get_model_store(legacy_embedding_model())
    logger.info(
        "Milvus 向量存储连接就绪",
        uri=store.uri,
        collection=store.collection_name,
        collection_exists=store._has_collection_sync(),
    )
    return store


async def get_embedding_store(model_name: str) -> MilvusChildStore:
    return await asyncio.to_thread(_get_model_store, model_name)


def close_milvus_store() -> None:
    """应用关闭时释放 Milvus 客户端连接"""
    with _stores_lock:
        stores = list(_stores.values())
        _stores.clear()
    for store in stores:
        store.close()
