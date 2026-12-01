# 测试查询扩展、父块融合、候选窗口和模型集合隔离。以模拟存储断开外部依赖。

from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock
from uuid import uuid4

from langchain_core.documents import Document
import pytest

from app.modules.knowledge.schemas import KnowledgeRetrievalConfig, RetrievePreviewRequest
from app.modules.knowledge.service import KnowledgeService
from app.modules.knowledge.retrieval import query_expansion, retriever
from app.modules.knowledge.retrieval.query_expansion import QueryExpansion
from app.modules.knowledge.retrieval.repository import KnowledgeIndexConfig


def _hit(parent, excerpt="命中子块", score=0.8):
    return Document(page_content=excerpt, metadata={"parent_id": str(parent.id)}), score


def _parent(kb_id):
    return SimpleNamespace(
        id=uuid4(), kb_id=kb_id, doc_id=uuid4(), file_name="manual.md",
        section_path=["配置"], content="权威父块正文",
    )


# 注入本次用例的配置、候选和父块数据，隔离 PostgreSQL 与 Milvus。
def _dependencies(monkeypatch, *, kb_id, search, parents, config):
    monkeypatch.setattr(retriever, "get_embedding_store", AsyncMock(return_value=SimpleNamespace(search=search)))
    read_parents = AsyncMock(side_effect=lambda user_id, ids: [p for p in parents if p.id in ids])
    read_config = AsyncMock(return_value=[KnowledgeIndexConfig(kb_id, {**config, "embedding_index_model": "test"})])
    monkeypatch.setattr(retriever.ParentChunkRepository, "fetch_enabled_isolated", read_parents)
    monkeypatch.setattr(retriever.ParentChunkRepository, "fetch_scoped_configs", read_config)
    return read_parents


# 保留原问题，限制可用改写数量并过滤重复。
@pytest.mark.asyncio
async def test_expansion_preserves_original_and_caps_unique_variants(monkeypatch):
    invoke = AsyncMock(return_value=QueryExpansion(queries=[
        " postgres   pool ", "  ", "x" * 2001, "连接池超时", "连接池容量", "第三个候选",
    ]))
    get_model = Mock(return_value=Mock(**{"with_structured_output.return_value.ainvoke": invoke}))
    monkeypatch.setattr(query_expansion, "get_role_model", get_model)
    assert await query_expansion.build_retrieval_queries("Postgres pool", "single") == ["Postgres pool"]
    get_model.assert_not_called()
    assert await query_expansion.build_retrieval_queries("Postgres pool", "multi_query") == [
        "Postgres pool", "连接池超时", "连接池容量",
    ]
    get_model.assert_called_once_with("router", disable_streaming=True)
    invoke.side_effect = TimeoutError()
    assert await query_expansion.build_retrieval_queries("Postgres pool", "multi_query") == ["Postgres pool"]


# 在精排之前排除无权限或不可检索的父块，重复子块只计同一名次。
@pytest.mark.asyncio
async def test_fusion_counts_each_parent_once_and_excludes_ineligible_before_rerank(monkeypatch):
    kb_id = uuid4()
    only_original, shared, disabled, other_kb = [_parent(kb_id) for _ in range(4)]
    other_kb.kb_id = uuid4()
    search = AsyncMock(side_effect=[
        [_hit(disabled, "停用的内容"), _hit(only_original, "原查询"), _hit(only_original), _hit(shared)],
        [_hit(other_kb, "其他库内容"), _hit(shared, "改写命中")],
        RuntimeError("补充查询暂不可用"),
    ])
    read_parents = _dependencies(
        monkeypatch, kb_id=kb_id, search=search, parents=[only_original, shared, other_kb],
        config={"query_strategy": "multi_query", "top_k": 2},
    )
    expand = AsyncMock(return_value=["原问题", "改写", "子问题"])
    monkeypatch.setattr(retriever, "build_retrieval_queries", expand)
    rerank = AsyncMock(side_effect=TimeoutError())
    monkeypatch.setattr(retriever, "get_role_reranker", lambda role: SimpleNamespace(rerank=rerank))

    items = await retriever.HybridParentRetriever().retrieve(user_id=7, query="原问题", kb_ids=[kb_id])

    assert [item.parent_id for item in items] == [shared.id, only_original.id]
    assert all(item.content == "权威父块正文" for item in items)
    assert search.await_count == 3
    for call in search.await_args_list:
        assert call.kwargs["expr"] == f'user_id == 7 and kb_id in ["{kb_id}"]'
    assert read_parents.await_args.args[0] == 7
    rerank.assert_awaited_once_with(query="原问题", documents=["改写命中", "原查询"], top_n=2)


# 父块不足时允许扩大候选窗口一次，避免不受控地请求更多向量。
@pytest.mark.asyncio
async def test_duplicate_child_hits_trigger_one_larger_candidate_window(monkeypatch):
    kb_id = uuid4()
    first, second = _parent(kb_id), _parent(kb_id)
    crowded_hits = [_hit(first)] * 12
    search = AsyncMock(side_effect=[crowded_hits, [*crowded_hits, _hit(second)]])
    _dependencies(monkeypatch, kb_id=kb_id, search=search, parents=[first, second], config={"rerank_enabled": False})
    results = await retriever.HybridParentRetriever().retrieve(user_id=7, query="连接池", kb_ids=[kb_id], top_k=2)
    assert [item.parent_id for item in results] == [first.id, second.id]
    assert [call.kwargs["fetch_k"] for call in search.await_args_list] == [12, 24]


# 跨多个向量空间时按集合分别搜，也支持显式限定某个相容模型。
@pytest.mark.asyncio
async def test_retrieval_uses_each_compatible_index_and_can_limit_to_one_embedding(monkeypatch):
    first, second = [_parent(uuid4()) for _ in range(2)]
    indexes = [
        KnowledgeIndexConfig(parent.kb_id, {"embedding_index_model": model, "rerank_enabled": False})
        for parent, model in ((first, "embed-a"), (second, "embed-b"))
    ]
    stores = {
        model: SimpleNamespace(search=AsyncMock(return_value=[_hit(parent)]))
        for parent, model in ((first, "embed-a"), (second, "embed-b"))
    }
    monkeypatch.setattr(retriever, "get_embedding_store", AsyncMock(side_effect=stores.__getitem__))
    monkeypatch.setattr(retriever.ParentChunkRepository, "fetch_scoped_configs", AsyncMock(return_value=indexes))
    monkeypatch.setattr(
        retriever.ParentChunkRepository, "fetch_enabled_isolated",
        AsyncMock(side_effect=lambda user_id, ids: [parent for parent in (first, second) if parent.id in ids]),
    )

    result = await retriever.HybridParentRetriever().retrieve(user_id=7, query="连接池")
    assert {item.parent_id for item in result} == {first.id, second.id}
    for parent, store in zip((first, second), stores.values(), strict=True):
        assert store.search.await_args.kwargs["expr"] == f'user_id == 7 and kb_id in ["{parent.kb_id}"]'

    result = await retriever.HybridParentRetriever().retrieve(
        user_id=7, query="连接池", embedding_model="embed-b",
    )
    assert [item.parent_id for item in result] == [second.id]
    assert stores["embed-a"].search.await_count == 1
    assert stores["embed-b"].search.await_count == 2


# 召回测试以所选主库策略为准，而非被其余库的配置覆盖。
@pytest.mark.asyncio
async def test_preview_uses_first_requested_kb_strategy(monkeypatch):
    first, second = uuid4(), uuid4()
    baseline = KnowledgeRetrievalConfig(embedding_model="embedding", rerank_model="rerank")
    assert baseline.query_strategy == "single"
    config = baseline.model_copy(update={"query_strategy": "multi_query", "top_k": 6})
    service = KnowledgeService(Mock())
    service.repo.list_owned_kbs_by_ids = AsyncMock(return_value=[
        SimpleNamespace(id=second, config=baseline.model_dump()),
        SimpleNamespace(id=first, config=config.model_dump()),
    ])
    retrieve = AsyncMock(return_value=[])
    monkeypatch.setattr(service.retriever, "retrieve", retrieve)
    await service.retrieve_preview(7, RetrievePreviewRequest(query="连接池", kb_ids=[first, second]))
    assert retrieve.await_args.kwargs["query_strategy"] == "multi_query"
    assert retrieve.await_args.kwargs["top_k"] == 6
