# 保存子块向量和 BM25 字段，父块正文仍由 PostgreSQL 提供。不同嵌入模型使用独立集合。

from __future__ import annotations  # 引入 annotations，供下文使用。

import asyncio  # 使用 Python 异步任务与事件循环。
from collections import OrderedDict  # 使用有序字典实现有界 LRU 缓存。
from hashlib import sha256  # 引入 sha256，供下文使用。
from threading import Lock  # 引入 Lock，供下文使用。

from langchain_core.documents import Document  # 引入 Document，供下文使用。
from langchain_core.embeddings import Embeddings  # 引入 Embeddings，供下文使用。
from langchain_milvus import BM25BuiltInFunction, Milvus  # 引入供本文件共用的 BM25BuiltInFunction、Milvus。
from pymilvus import DataType, Function, FunctionType, MilvusClient  # 引入供本文件共用的 DataType、Function、FunctionType。

from app.core.config import settings  # 引入 settings，供下文使用。
from app.core.logging import get_logger  # 获取结构化日志器。
from app.infra.llm import ModelRegistry  # 引入 model_registry，供下文使用。

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。

_RRF_RANKER = Function(  # 创建 Function 实例，结果存入_RRF_RANKER。
    name="rrf_hybrid_ranker",  # 为调用传入 name。
    input_field_names=[],  # 为调用传入 input_field_names。
    function_type=FunctionType.RERANK,  # 为调用传入 function_type。
    params={"reranker": "rrf", "k": 60},  # 为调用传入 params。
)  # 结束 Function 的参数列表。
_DENSE_ONLY_RANKER = Function(  # 创建 Function 实例，结果存入_DENSE_ONLY_RANKER。
    name="dense_only_ranker",  # 为调用传入 name。
    input_field_names=[],  # 为调用传入 input_field_names。
    function_type=FunctionType.RERANK,  # 为调用传入 function_type。
    params={"reranker": "weighted", "weights": [1.0, 0.0]},  # 为调用传入 params。
)  # 结束 Function 的参数列表。


class MilvusChildStore:  # 定义 MilvusChildStore 的数据结构与行为。
    """Milvus 3.0 子向量库封装：支持 Dense + 中文 BM25 双路混合召回与标量多租户隔离"""

    def __init__(self, *, collection_name: str, uri: str, embedding: Embeddings) -> None:  # 初始化实例持有的依赖与内部状态。
        self.collection_name = collection_name  # 设置self.collection_name。
        self.uri = uri  # 设置self.uri。
        self._embedding = embedding  # 设置self._embedding。
        self._lock = Lock()  # 创建 Lock 实例，结果存入self._lock。
        self._vector_store = self._build_vector_store()  # _build_vector_store 的结果，结果存入self._vector_store。

    # 初始化稠密向量与内建 BM25 字段。元数据保存用户、库、文档和父块 ID，供查询过滤与回表。
    def _build_vector_store(self) -> Milvus:  # 初始化稠密向量与内建 BM25 字段。元数据保存用户、库、文档和父块 ID，供查询过滤与回表。
        return Milvus(  # 返回创建 Milvus 实例。
            embedding_function=self._embedding,  # 为调用传入 embedding_function。
            collection_name=self.collection_name,  # 为调用传入 collection_name。
            builtin_function=BM25BuiltInFunction(analyzer_params={"type": "chinese"}),  # 为调用传入 analyzer_params。
            vector_field=["dense", "sparse"],  # 为调用传入 vector_field。
            connection_args={"uri": self.uri},  # 为调用传入 connection_args。
            metadata_schema={  # 为调用传入 metadata_schema。
                "user_id": {"dtype": DataType.INT64},  # 将账户 ID加入当前映射。
                "kb_id": {"dtype": DataType.VARCHAR, "kwargs": {"max_length": 64}},  # 将知识库 ID加入当前映射。
                "doc_id": {"dtype": DataType.VARCHAR, "kwargs": {"max_length": 64}},  # 将文档 ID加入当前映射。
                "parent_id": {"dtype": DataType.VARCHAR, "kwargs": {"max_length": 64}},  # 将父块 ID加入当前映射。
            },  # 结束当前键值映射。
            auto_id=True,  # 为调用传入 auto_id。
        )  # 结束 Milvus 的参数列表。

    # 已有集合可能由其他进程建成。首次使用时重新绑定，之后复用客户端。
    def _ensure_collection_bound_sync(self) -> bool:  # 已有集合可能由其他进程建成。首次使用时重新绑定，之后复用客户端。
        """多进程部署时若其他进程新建了 Collection，自动重新绑定客户端以避免永久空召回"""
        if not self._has_collection_sync():  # 仅当条件成立时执行：未满足_has_collection_sync 的结果。
            return False  # 返回假。
        if self._vector_store.col is None:  # 仅当条件成立时执行：当前实例的 _vector_store的 col指向空值。
            with self._lock:  # 在受控上下文中当前实例的 _lock，退出时自动清理。
                if self._vector_store.col is None:  # 仅当条件成立时执行：当前实例的 _vector_store的 col指向空值。
                    old_store = self._vector_store  # 设置old_store。
                    self._vector_store = self._build_vector_store()  # _build_vector_store 的结果，结果存入self._vector_store。
                    try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
                        old_store.client.close()  # 执行 close 步骤。
                    except Exception:  # noqa: BLE001
                        pass  # 该分支有意保持当前状态。
        return self._vector_store.col is not None  # 返回当前实例的 _vector_store的 col不指向空值。

    def _has_collection_sync(self) -> bool:  # 声明 _has_collection_sync 入口，具体输入和返回值由签名约束。
        return bool(self._vector_store.client.has_collection(self.collection_name))  # 返回bool 的结果。

    # 在同步 SDK 边界写入子块，空批次直接返回。
    def _add_documents_sync(self, documents: list[Document]) -> list[str | int]:  # 在同步 SDK 边界写入子块，空批次直接返回。
        if not documents:  # 仅当条件成立时执行：未满足documents。
            return []  # 返回有序列表。
        return list(self._vector_store.add_documents(documents))  # 返回展开为列表。

    # 按既有索引上的文档或知识库范围清理向量。没有集合时无需创建。
    def _delete_by_expr_sync(self, expr: str) -> None:  # 按既有索引上的文档或知识库范围清理向量。没有集合时无需创建。
        if not self._ensure_collection_bound_sync():  # 仅当条件成立时执行：未满足_ensure_collection_bound_sync 的结果。
            return  # 提前退出本步骤并保留既有结果。
        self._vector_store.delete(expr=expr)  # 按指定条件移除记录。

    # 按调用方选择使用混合或纯稠密排名，保留租户表达式过滤。
    def _search_sync(  # 按调用方选择使用混合或纯稠密排名，保留租户表达式过滤。
        self,  # 由 Python 传入当前实例。
        *,  # 后续参数只能按名称传入。
        query: str,  # 传入检索查询。
        expr: str,  # 接收参数 expr，类型由签名约束。
        fetch_k: int,  # 接收参数 fetch_k，类型由签名约束。
        hybrid_bm25: bool,  # 接收参数 hybrid_bm25，类型由签名约束。
    ) -> list[tuple[Document, float]]:  # 使用list作为当前表达式的输入。
        if not self._ensure_collection_bound_sync():  # 仅当条件成立时执行：未满足_ensure_collection_bound_sync 的结果。
            return []  # 返回有序列表。
        ranker = _RRF_RANKER if hybrid_bm25 else _DENSE_ONLY_RANKER  # 按当前条件为ranker选择对应值。
        return list(  # 返回展开为列表。
            self._vector_store.similarity_search_with_score(  # 为返回值组装当前分项。
                query,  # 为返回值组装当前分项。
                k=fetch_k,  # 为调用传入 k。
                fetch_k=fetch_k,  # 为调用传入 fetch_k。
                expr=expr,  # 为调用传入 expr。
                reranker=ranker,  # 为调用传入 reranker。
            )  # 结束 self._vector_store.similarity_search_with_score 的参数列表。
        )  # 结束 list 的参数列表。

    async def add_documents(self, documents: list[Document]) -> list[str | int]:  # 声明异步 add_documents 入口，具体输入和返回值由签名约束。
        """异步写入切分后的子文档块（自动生成 Dense 向量与中文 BM25 Sparse 向量）"""
        return await asyncio.to_thread(self._add_documents_sync, documents)  # 返回等待to_thread 的结果。

    async def delete_by_expr(self, expr: str) -> None:  # 声明异步 delete_by_expr 入口，具体输入和返回值由签名约束。
        """按标量过滤表达式安全删除对应子块（Collection 尚未创建时直接跳过）"""
        await asyncio.to_thread(self._delete_by_expr_sync, expr)  # 等待to_thread 的结果完成。

    async def search(  # 声明异步 search 入口，具体输入和返回值由签名约束。
        self,  # 由 Python 传入当前实例。
        *,  # 后续参数只能按名称传入。
        query: str,  # 传入检索查询。
        expr: str,  # 接收参数 expr，类型由签名约束。
        fetch_k: int,  # 接收参数 fetch_k，类型由签名约束。
        hybrid_bm25: bool = True,  # 接收参数 hybrid_bm25，类型由签名约束。
    ) -> list[tuple[Document, float]]:  # 使用list作为当前表达式的输入。
        """执行标量隔离 + 混合/稠密向量召回"""
        return await asyncio.to_thread(  # 返回等待to_thread 的结果。
            self._search_sync,  # 为返回值组装当前分项。
            query=query,  # 提供检索查询。
            expr=expr,  # 为调用传入 expr。
            fetch_k=fetch_k,  # 为调用传入 fetch_k。
            hybrid_bm25=hybrid_bm25,  # 为调用传入 hybrid_bm25。
        )  # 结束 asyncio.to_thread 的参数列表。

    def close(self) -> None:  # 声明 close 入口，具体输入和返回值由签名约束。
        self._vector_store.client.close()  # 执行 close 步骤。


MAX_CACHED_STORES = 32  # 进程内有界 LRU 缓存上限，防止模型换代或轮换 API Key 后 gRPC 客户端泄漏。

_stores: OrderedDict[tuple[str, bytes], MilvusChildStore] = OrderedDict()  # 有界 LRU 向量库客户端缓存。
_delete_clients: dict[str, MilvusClient] = {}  # 按 uri 复用的删除用 MilvusClient 连接池。
_stores_lock = Lock()  # 创建 Lock 实例，结果存入_stores_lock。


# 新索引以基础名和模型名为命名空间。每个模型使用独立集合。
def collection_name_for_model(model_name: str, index_key: str) -> str:  # 新索引以基础名和模型名为命名空间。每个模型使用独立集合。
    base = settings.rag.milvus_collection  # 设置base。
    suffix = sha256(f"{base}/{model_name}/{index_key}".encode()).hexdigest()[:24]  # 设置suffix。
    return f"{base[:227]}_v3_{suffix}"  # 返回带运行值的文本。


def _get_model_store(model_name: str, *, catalog: ModelRegistry) -> MilvusChildStore:  # 声明 _get_model_store 入口，具体输入和返回值由签名约束。
    # 固定同一快照读取索引身份和客户端，即使此时另一个请求正在更新目录。
    name = collection_name_for_model(model_name, catalog.embedding_index_key(model_name))  # collection_name_for_model 的结果，结果存入name。
    cache_key = (name, catalog.embedding_connection_key(model_name))  # 设置cache_key。
    evicted: list[MilvusChildStore] = []
    with _stores_lock:  # 在受控上下文中_stores_lock，退出时自动清理。
        store = _stores.get(cache_key)  # 查找指定键并允许按默认值处理缺失，结果存入store。
        if store is not None:
            _stores.move_to_end(cache_key)
            return store
        store = MilvusChildStore(  # 创建 MilvusChildStore 实例，结果存入store。
            collection_name=name,  # 为调用传入 collection_name。
            uri=settings.rag.milvus_uri,  # 为调用传入 uri。
            embedding=catalog.get_embedding(model_name),  # 为调用传入 embedding。
        )  # 结束 MilvusChildStore 的参数列表。
        _stores[cache_key] = store  # 设置_stores[cache_key]。
        while len(_stores) > MAX_CACHED_STORES:
            _, old_store = _stores.popitem(last=False)
            evicted.append(old_store)
    for old_store in evicted:
        try:
            old_store.close()
        except Exception:  # noqa: BLE001
            logger.warning("关闭已淘汰的 Milvus 客户端失败", collection=old_store.collection_name, exc_info=True)
    return store  # 返回store。


# 将同步客户端获取操作移到线程，保持异步请求响应能力。
async def get_embedding_store(model_name: str, *, catalog: ModelRegistry) -> MilvusChildStore:  # 将同步客户端获取操作移到线程，保持异步请求响应能力。
    return await asyncio.to_thread(_get_model_store, model_name, catalog=catalog)  # 返回等待to_thread 的结果。


# 释放各嵌入模型的 Milvus 连接并清理进程内缓存。
def _get_delete_client(uri: str) -> MilvusClient:
    """按 uri 复用模块级 MilvusClient，避免每次删向量重建 gRPC 连接。"""
    with _stores_lock:
        client = _delete_clients.get(uri)
        if client is None:
            client = MilvusClient(uri=uri)
            _delete_clients[uri] = client
        return client


def close_milvus_store() -> None:  # 释放各嵌入模型的 Milvus 连接并清理进程内缓存。
    """应用关闭时释放 Milvus 客户端连接"""
    with _stores_lock:  # 在受控上下文中_stores_lock，退出时自动清理。
        stores = list(_stores.values())  # 展开为列表，结果存入stores。
        _stores.clear()  # 执行 clear 步骤。
        delete_clients = list(_delete_clients.values())
        _delete_clients.clear()
    for store in stores:  # 逐项处理stores中的 store。
        try:
            store.close()  # 执行 close 步骤。
        except Exception:  # noqa: BLE001
            pass
    for client in delete_clients:
        try:
            client.close()
        except Exception:  # noqa: BLE001
            pass


def _delete_collection_vectors_sync(collection_name: str, expr: str) -> None:
    """按集合名直接清理向量，不依赖已变更或已停用的模型连接配置。"""
    client = _get_delete_client(settings.rag.milvus_uri)
    if not client.has_collection(collection_name):
        return
    client.delete(collection_name=collection_name, filter=expr)


async def delete_vectors_for_collection(collection_name: str, expr: str) -> None:
    """异步按集合名与过滤表达式删除对应代际的 Milvus 子块。"""
    await asyncio.to_thread(_delete_collection_vectors_sync, collection_name, expr)
