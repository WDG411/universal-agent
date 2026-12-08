# 测试查询扩展、父块融合、候选窗口和模型集合隔离。以模拟存储断开外部依赖。

from types import SimpleNamespace  # 引入 SimpleNamespace，供下文使用。
from unittest.mock import AsyncMock, Mock  # 模拟协程并记录等待参数。
from uuid import uuid4  # 生成独立的随机标识。

from langchain_core.documents import Document  # 引入 Document，供下文使用。
import pytest  # 声明测试用例、断言辅助和 fixtures。

# 引入供本文件共用的 KnowledgeRetrievalConfig、RetrievePreviewRequest。
from app.modules.knowledge.schemas import KnowledgeRetrievalConfig, RetrievePreviewRequest
from app.modules.knowledge.service import KnowledgeService  # 引入 KnowledgeService，供下文使用。
from app.modules.knowledge.retrieval import query_expansion, retriever  # 引入供本文件共用的 query_expansion、retriever。
from app.modules.knowledge.retrieval.query_expansion import QueryExpansion  # 引入 QueryExpansion，供下文使用。
from app.modules.knowledge.retrieval.repository import KnowledgeIndexConfig  # 引入 KnowledgeIndexConfig，供下文使用。


def _hit(parent, excerpt="命中子块", score=0.8):  # 声明 _hit 入口，具体输入和返回值由签名约束。
    return Document(page_content=excerpt, metadata={"parent_id": str(parent.id)}), score  # 返回有序元组。


def _parent(kb_id):  # 声明 _parent 入口，具体输入和返回值由签名约束。
    return SimpleNamespace(  # 返回创建 SimpleNamespace 实例。
        id=uuid4(), kb_id=kb_id, doc_id=uuid4(), file_name="manual.md",  # 为调用传入 id。
        section_path=["配置"], content="权威父块正文",  # 提供章节层级。
    )  # 结束 SimpleNamespace 的参数列表。


# 注入本次用例的配置、候选和父块数据，隔离 PostgreSQL 与 Milvus。
def _dependencies(monkeypatch, *, kb_id, search, parents, config):  # 注入本次用例的配置、候选和父块数据，隔离 PostgreSQL 与 Milvus。
    monkeypatch.setattr(retriever, "get_user_catalog", AsyncMock())
    monkeypatch.setattr(retriever, "get_embedding_store", AsyncMock(return_value=SimpleNamespace(search=search)))  # 调用 setattr 处理当前值。
    read_parents = AsyncMock(side_effect=lambda user_id, ids: [p for p in parents if p.id in ids])  # 创建 AsyncMock 实例，结果存入read_parents。
    read_config = AsyncMock(return_value=[KnowledgeIndexConfig(kb_id, config, "test")])  # 创建 AsyncMock 实例，结果存入read_config。
    monkeypatch.setattr(retriever.ParentChunkRepository, "fetch_enabled_isolated", read_parents)  # 调用 setattr 处理当前值。
    monkeypatch.setattr(retriever.ParentChunkRepository, "fetch_scoped_configs", read_config)  # 调用 setattr 处理当前值。
    return read_parents  # 返回read_parents。


# 保留原问题，限制可用改写数量并过滤重复。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
# 验证 expansion preserves original and caps unique variants 场景。
async def test_expansion_preserves_original_and_caps_unique_variants(monkeypatch):
    invoke = AsyncMock(return_value=QueryExpansion(queries=[  # 创建 AsyncMock 实例，结果存入invoke。
        " postgres   pool ", "  ", "x" * 2001, "连接池超时", "连接池容量", "第三个候选",  # 附加这行文字到当前模板或固定值。
    ]))  # 结束当前集合。
    get_model = Mock(return_value=Mock(**{"with_structured_output.return_value.ainvoke": invoke}))  # 创建 Mock 实例，结果存入get_model。
    monkeypatch.setattr(query_expansion, "get_role_model", get_model)  # 调用 setattr 处理当前值。
    assert await query_expansion.build_retrieval_queries("Postgres pool", "single", user_id=1) == ["Postgres pool"]  # 验证等待组装 retrieval_queries等于有序列表。
    get_model.assert_not_called()  # 核对该依赖没有执行。
    assert await query_expansion.build_retrieval_queries("Postgres pool", "multi_query", user_id=1) == [  # 验证等待组装 retrieval_queries等于有序列表。
        "Postgres pool", "连接池超时", "连接池容量",  # 提供当前调用所需的文本或标识。
    ]  # 结束当前集合。
    get_model.assert_called_once_with("query_expansion", user_id=1, disable_streaming=True)  # 核对仅一次调用且参数完整匹配。
    invoke.side_effect = TimeoutError()  # 创建 TimeoutError 实例，结果存入invoke.side_effect。
    assert await query_expansion.build_retrieval_queries("Postgres pool", "multi_query", user_id=1) == ["Postgres pool"]  # 验证等待组装 retrieval_queries等于有序列表。


# 在精排之前排除无权限或不可检索的父块，重复子块只计同一名次。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
# 验证 fusion counts each parent once and excludes ineligible before rerank 场景。
async def test_fusion_counts_each_parent_once_and_excludes_ineligible_before_rerank(monkeypatch):
    kb_id = uuid4()  # 生成独立的随机标识，结果存入知识库 ID。
    only_original, shared, disabled, other_kb = [_parent(kb_id) for _ in range(4)]  # 设置(only_original, shared, disabled, other_kb)。
    other_kb.kb_id = uuid4()  # 生成独立的随机标识，结果存入other_kb.kb_id。
    search = AsyncMock(side_effect=[  # 创建 AsyncMock 实例，结果存入search。
        [_hit(disabled, "停用的内容"), _hit(only_original, "原查询"), _hit(only_original), _hit(shared)],  # 使用_hit作为当前表达式的输入。
        [_hit(other_kb, "其他库内容"), _hit(shared, "改写命中")],  # 使用_hit作为当前表达式的输入。
        RuntimeError("补充查询暂不可用"),  # 使用RuntimeError作为当前表达式的输入。
    ])  # 结束当前集合。
    read_parents = _dependencies(  # _dependencies 的结果，结果存入read_parents。
        monkeypatch, kb_id=kb_id, search=search, parents=[only_original, shared, other_kb],  # 提供知识库 ID。
        config={"query_strategy": "multi_query", "top_k": 2},  # 提供执行配置。
    )  # 结束 _dependencies 的参数列表。
    expand = AsyncMock(return_value=["原问题", "改写", "子问题"])  # 创建 AsyncMock 实例，结果存入expand。
    monkeypatch.setattr(retriever, "build_retrieval_queries", expand)  # 调用 setattr 处理当前值。
    rerank = AsyncMock(side_effect=TimeoutError())  # 创建 AsyncMock 实例，结果存入rerank。
    monkeypatch.setattr(retriever, "get_role_reranker", lambda role, *, user_id: SimpleNamespace(rerank=rerank))  # 调用 setattr 处理当前值。

    items = await retriever.HybridParentRetriever().retrieve(user_id=7, query="原问题", kb_ids=[kb_id])  # 等待retrieve 的结果，结果存入items。

    assert [item.parent_id for item in items] == [shared.id, only_original.id]  # 验证逐项生成的列表等于有序列表。
    assert all(item.content == "权威父块正文" for item in items)  # 验证all 的结果满足本用例的预期。
    assert search.await_count == 3  # 验证search的 await_count等于3。
    for call in search.await_args_list:  # 逐项处理search的 await_args_list中的 call。
        assert call.kwargs["expr"] == f'user_id == 7 and kb_id in ["{kb_id}"]'  # 验证具名参数中指定的项等于带运行值的文本。
    assert read_parents.await_args.args[0] == 7  # 验证调用参数中指定的项等于7。
    rerank.assert_awaited_once_with(query="原问题", documents=["改写命中", "原查询"], top_n=2)  # 核对仅一次异步调用且参数完整匹配。


# 父块不足时允许扩大候选窗口一次，避免不受控地请求更多向量。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
# 验证 duplicate child hits trigger one larger candidate window 场景。
async def test_duplicate_child_hits_trigger_one_larger_candidate_window(monkeypatch):
    kb_id = uuid4()  # 生成独立的随机标识，结果存入知识库 ID。
    first, second = _parent(kb_id), _parent(kb_id)  # 设置(first, second)。
    crowded_hits = [_hit(first)] * 12  # 设置crowded_hits。
    search = AsyncMock(side_effect=[crowded_hits, [*crowded_hits, _hit(second)]])  # 创建 AsyncMock 实例，结果存入search。
    _dependencies(monkeypatch, kb_id=kb_id, search=search, parents=[first, second], config={"rerank_enabled": False})  # 调用 _dependencies 处理当前值。
    results = await retriever.HybridParentRetriever().retrieve(user_id=7, query="连接池", kb_ids=[kb_id], top_k=2)  # 等待retrieve 的结果，结果存入results。
    assert [item.parent_id for item in results] == [first.id, second.id]  # 验证逐项生成的列表等于有序列表。
    assert [call.kwargs["fetch_k"] for call in search.await_args_list] == [12, 24]  # 验证逐项生成的列表等于有序列表。


# 跨多个向量空间时按集合分别搜，也支持显式限定某个相容模型。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
# 验证 retrieval uses each compatible index and can limit to one embedding 场景。
async def test_retrieval_uses_each_compatible_index_and_can_limit_to_one_embedding(monkeypatch):
    first, second = [_parent(uuid4()) for _ in range(2)]  # 设置(first, second)。
    indexes = [  # 设置indexes。
        KnowledgeIndexConfig(parent.kb_id, {"rerank_enabled": False}, model)  # 使用模型客户端作为当前表达式的输入。
        for parent, model in ((first, "embed-a"), (second, "embed-b"))  # 持续消费当前序列的元素。
    ]  # 结束参数声明，进入函数体。
    stores = {  # 设置stores。
        model: SimpleNamespace(search=AsyncMock(return_value=[_hit(parent)]))  # 为调用传入 return_value。
        for parent, model in ((first, "embed-a"), (second, "embed-b"))  # 持续消费当前序列的元素。
    }  # 结束参数声明，进入函数体。
    monkeypatch.setattr(
        retriever,
        "get_user_catalog",
        AsyncMock(return_value=SimpleNamespace(list_embeddings=lambda: ["embed-a", "embed-b"])),
    )
    monkeypatch.setattr(retriever, "get_embedding_store", AsyncMock(side_effect=lambda name, *, catalog: stores[name]))  # 调用 setattr 处理当前值。
    monkeypatch.setattr(retriever.ParentChunkRepository, "fetch_scoped_configs", AsyncMock(return_value=indexes))  # 调用 setattr 处理当前值。
    monkeypatch.setattr(  # 调用 setattr 处理当前值。
        retriever.ParentChunkRepository, "fetch_enabled_isolated",  # 使用retriever作为当前表达式的输入。
        AsyncMock(side_effect=lambda user_id, ids: [parent for parent in (first, second) if parent.id in ids]),  # 接收参数 ids，类型由签名约束。
    )  # 结束参数声明，进入函数体。

    result = await retriever.HybridParentRetriever().retrieve(user_id=7, query="连接池")  # 等待retrieve 的结果，结果存入result。
    assert {item.parent_id for item in result} == {first.id, second.id}  # 验证此处表达式的结果等于去重集合。
    for parent, store in zip((first, second), stores.values(), strict=True):  # 逐项处理zip 的结果中的 有序元组。
        assert store.search.await_args.kwargs["expr"] == f'user_id == 7 and kb_id in ["{parent.kb_id}"]'  # 验证具名参数中指定的项等于带运行值的文本。

    result = await retriever.HybridParentRetriever().retrieve(  # 等待retrieve 的结果，结果存入result。
        user_id=7, query="连接池", embedding_model="embed-b",  # 提供账户 ID。
    )  # 结束 retriever.HybridParentRetriever().retrieve 的参数列表。
    assert [item.parent_id for item in result] == [second.id]  # 验证逐项生成的列表等于有序列表。
    assert stores["embed-a"].search.await_count == 1  # 验证stores中指定的项的 search的 await_count等于1。
    assert stores["embed-b"].search.await_count == 2  # 验证stores中指定的项的 search的 await_count等于2。


# 召回测试以所选主库策略为准，而非被其余库的配置覆盖。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
async def test_preview_uses_first_requested_kb_strategy(monkeypatch):  # 验证 preview uses first requested kb strategy 场景。
    first, second = uuid4(), uuid4()  # 设置(first, second)。
    baseline = KnowledgeRetrievalConfig(embedding_model="embedding", rerank_model="rerank")  # 创建 KnowledgeRetrievalConfig 实例，结果存入baseline。
    assert baseline.query_strategy == "single"  # 验证baseline的 query_strategy等于「single」。
    config = baseline.model_copy(update={"query_strategy": "multi_query", "top_k": 6})  # 复制模型并应用更新，结果存入执行配置。
    service = KnowledgeService(Mock())  # 创建 KnowledgeService 实例，结果存入service。
    service.repo.list_owned_kbs_by_ids = AsyncMock(return_value=[  # 创建 AsyncMock 实例，结果存入service.repo.list_owned_kbs_by_ids。
        SimpleNamespace(id=second, config=baseline.model_dump(), embedding_model="embedding"),  # 为调用传入 id。
        SimpleNamespace(id=first, config=config.model_dump(), embedding_model="embedding"),  # 为调用传入 id。
    ])  # 结束当前集合。
    retrieve = AsyncMock(return_value=[])  # 创建 AsyncMock 实例，结果存入retrieve。
    monkeypatch.setattr(service.retriever, "retrieve", retrieve)  # 调用 setattr 处理当前值。
    await service.retrieve_preview(7, RetrievePreviewRequest(query="连接池", kb_ids=[first, second]))  # 等待retrieve_preview 的结果完成。
    assert set(retrieve.await_args.kwargs["kb_ids"]) == {first, second}  # 验证限定在归属知识库范围内。
    assert retrieve.await_args.kwargs["query"] == "连接池"
