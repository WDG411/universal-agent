"""验证多知识库配置确定性合并、runs 与 knowledge 解耦协议、回复后合规监控容错与 fail-closed、用户级事件总线。"""

from __future__ import annotations

import asyncio
from types import SimpleNamespace
from unittest.mock import AsyncMock
from uuid import uuid4

import pytest

from app.core.exceptions import ConflictError
from app.modules.knowledge.retrieval.repository import KnowledgeIndexConfig
from app.modules.knowledge.retrieval.retriever import _merge_scoped_configs
from app.modules.runs.engine.compliance_monitor import StreamingComplianceMonitor
from app.modules.runs.engine.schemas import ReviewDecision
from app.modules.runs.schemas import ChatStreamRequest
from app.modules.runs.service import ChatService
from app.modules.runs.thread_events import ThreadEventBus


def test_merge_scoped_configs_is_order_independent_and_preserves_enabled_features():
    kb_primary = uuid4()
    kb_secondary = uuid4()
    cfg_primary = {"top_k": 6, "hybrid_bm25": False, "rerank_enabled": False, "query_strategy": "single"}
    cfg_secondary = {
        "top_k": 2,
        "hybrid_bm25": True,
        "rerank_enabled": True,
        "rerank_model": "gte-rerank-v2",
        "query_strategy": "multi_query",
    }

    # 无论数据库返回顺序如何，按传入 kb_ids 顺序合并的结果必须完全一致
    forward = _merge_scoped_configs(
        [KnowledgeIndexConfig(kb_primary, cfg_primary, "e1"), KnowledgeIndexConfig(kb_secondary, cfg_secondary, "e1")],
        [kb_primary, kb_secondary],
    )
    reversed_sql = _merge_scoped_configs(
        [KnowledgeIndexConfig(kb_secondary, cfg_secondary, "e1"), KnowledgeIndexConfig(kb_primary, cfg_primary, "e1")],
        [kb_primary, kb_secondary],
    )
    assert forward == reversed_sql
    assert forward["top_k"] == 6
    assert forward["hybrid_bm25"] is True
    assert forward["rerank_enabled"] is True
    assert forward["rerank_model"] == "gte-rerank-v2"
    assert forward["query_strategy"] == "multi_query"


@pytest.mark.asyncio
async def test_chat_service_validates_scoped_embeddings_via_injected_protocol():
    kb_id = uuid4()
    scoped_lookup = AsyncMock(return_value=["embed-a", "embed-b"])
    svc = ChatService(
        thread_service=SimpleNamespace(),
        execution=SimpleNamespace(),
        gate=SimpleNamespace(),
        scoped_embeddings_lookup=scoped_lookup,
    )
    catalog = SimpleNamespace(
        list_models=lambda: ["chat-1"],
        list_embeddings=lambda: ["embed-a", "embed-b"],
        list_rerankers=lambda: [],
        list_roles=lambda: {},
    )
    req = ChatStreamRequest(thread_id=uuid4(), message="hi", kb_ids=[kb_id], models={"embedding": "embed-a"})
    with pytest.raises(ConflictError) as exc_info:
        await svc._validate_model_selections(7, req, catalog)
    assert exc_info.value.code == "EMBEDDING_INDEX_CONFLICT"
    scoped_lookup.assert_awaited_once_with(7, [kb_id])


@pytest.mark.asyncio
async def test_compliance_monitor_tracks_errors_and_supports_fail_closed():
    async def broken_review(**_kwargs):
        raise TimeoutError("reviewer timeout")

    open_monitor = StreamingComplianceMonitor(review_strategy=broken_review, user_query="你好", fail_closed=False)
    open_monitor.feed_answer("m1", "测试正文")
    verdict = await open_monitor.review_completed_turn()
    assert verdict is None
    assert open_monitor.is_violated is False
    assert open_monitor.check_error_count == 1

    closed_monitor = StreamingComplianceMonitor(review_strategy=broken_review, user_query="你好", fail_closed=True)
    closed_monitor.feed_answer("m1", "测试正文")
    verdict = await closed_monitor.review_completed_turn()
    assert isinstance(verdict, ReviewDecision)
    assert verdict.passed is False
    assert closed_monitor.is_violated is True
    assert closed_monitor.check_error_count == 1


@pytest.mark.asyncio
async def test_thread_event_bus_delivers_retroactive_compliance_violation_locally():
    bus = ThreadEventBus()
    with bus.subscribe(42) as queue:
        await bus.publish(
            42,
            "compliance_violation",
            {
                "thread_id": "t-1",
                "run_id": "r-1",
                "message_id": "m-1",
                "blocked_message_id": "m-1",
                "violated_rules": ["测试规则"],
                "notice": "内容已拦截",
            },
        )
        event_name, payload = await asyncio.wait_for(queue.get(), timeout=1.0)
        assert event_name == "compliance_violation"
        assert payload["thread_id"] == "t-1"
        assert payload["message_id"] == "m-1"
