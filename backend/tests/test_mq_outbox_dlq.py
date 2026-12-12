# Stage 2 离线单测：覆盖 RabbitMQ 阶梯重试与 DLQ、幂等消费分发器、Transactional Outbox 中继、
# 以及知识库上传/删除无锁化（FOR UPDATE 期间零 MinIO/Milvus 外部 I/O）与三个核心事件处理器。

from __future__ import annotations

import asyncio
from contextlib import asynccontextmanager
from datetime import datetime, timedelta, timezone
import io
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock
from uuid import uuid4

from fastapi import UploadFile
import pytest

from app.core.config import RabbitMQSettings, settings
from app.infra.mq import (
    DLX_EXCHANGE,
    DLQ_ROUTING_KEY,
    EventMessage,
    IdempotentEventDispatcher,
    InMemoryEventBroker,
    OutboxEvent,
    OutboxRelay,
    QUEUE_RESOURCE_CLEANUP,
    RETRY_EXCHANGE,
    RETRY_LEVELS,
    ROUTING_CHAT_COMPLIANCE_CHECK,
    ROUTING_KNOWLEDGE_INGEST_REQUESTED,
    ROUTING_RESOURCE_CLEANUP_REQUESTED,
    RabbitMqBroker,
    handle_resource_cleanup,
    select_retry_routing_key,
    topic_matches,
)
from app.modules.knowledge import document_service, service as kb_service, vector_cleanup
from app.modules.knowledge.mq_handlers import make_knowledge_ingest_handler
from app.modules.runs.mq_handlers import handle_chat_compliance_check


def test_rabbitmq_settings_defaults_and_url_encoding(monkeypatch):
    monkeypatch.delenv("RABBITMQ_ENABLED", raising=False)
    monkeypatch.delenv("RABBITMQ_VHOST", raising=False)
    cfg = RabbitMQSettings()
    assert cfg.enabled is False
    assert cfg.host == "127.0.0.1"
    assert cfg.port == 5672
    assert cfg.prefetch_count == 4
    assert cfg.max_retries == 3
    assert cfg.url.startswith("amqp://")
    assert cfg.url.endswith("@127.0.0.1:5672/")

    custom = RabbitMQSettings(RABBITMQ_VHOST="/prod-agent", INFRA_USER="u@1", INFRA_PASSWORD="p/w")
    assert custom.url == "amqp://u%401:p%2Fw@127.0.0.1:5672/prod-agent"

    # RabbitMqBroker 可在未安装 aio_pika 的离线环境安全实例化（懒加载）
    broker = RabbitMqBroker(cfg.url, prefetch_count=cfg.prefetch_count, max_retries=cfg.max_retries)
    assert broker is not None


def test_stepped_retry_topology_and_dlq_routing():
    assert [(lvl.queue_name, lvl.ttl_ms) for lvl in RETRY_LEVELS] == [
        ("q.retry.10s", 10_000),
        ("q.retry.60s", 60_000),
        ("q.retry.300s", 300_000),
    ]
    assert select_retry_routing_key(0, max_retries=3) == (RETRY_EXCHANGE, "retry.10s")
    assert select_retry_routing_key(1, max_retries=3) == (RETRY_EXCHANGE, "retry.60s")
    assert select_retry_routing_key(2, max_retries=3) == (RETRY_EXCHANGE, "retry.300s")
    assert select_retry_routing_key(3, max_retries=3) == (DLX_EXCHANGE, DLQ_ROUTING_KEY)
    assert select_retry_routing_key(9, max_retries=3) == (DLX_EXCHANGE, DLQ_ROUTING_KEY)
    assert select_retry_routing_key(0, max_retries=0) == (DLX_EXCHANGE, DLQ_ROUTING_KEY)

    assert topic_matches("resource.cleanup.requested", "resource.cleanup.#") is True
    assert topic_matches("knowledge.ingest.requested", "resource.cleanup.#") is False


@pytest.mark.asyncio
async def test_in_memory_broker_stepped_retries_then_dlq():
    broker = InMemoryEventBroker(max_retries=3)
    await broker.connect()

    attempts = 0

    async def always_fail(msg: EventMessage) -> None:
        nonlocal attempts
        attempts += 1
        raise RuntimeError(f"boom-{attempts}")

    await broker.consume(QUEUE_RESOURCE_CLEANUP, always_fail)
    await broker.publish(
        EventMessage(
            event_key="evt-dlq-1",
            routing_key=ROUTING_RESOURCE_CLEANUP_REQUESTED,
            payload={"doc_ids": ["d1"]},
        )
    )

    steps = await broker.drain_queue(QUEUE_RESOURCE_CLEANUP)
    assert steps == 4  # 首次消费 + 3 次阶梯重试（10s -> 60s -> 300s）后进入 DLQ
    assert attempts == 4
    assert [rk for rk, _ in broker.retried] == ["retry.10s", "retry.60s", "retry.300s"]
    assert [m.retry_count for _, m in broker.retried] == [1, 2, 3]
    assert len(broker.dlq) == 1
    assert broker.dlq[0].event_key == "evt-dlq-1"
    assert broker.dlq[0].retry_count == 3


@pytest.mark.asyncio
async def test_idempotent_event_dispatcher_deduplicates_and_releases_on_failure():
    consumed: dict[tuple[str, str], str] = {}

    class FakeSession:
        async def scalar(self, stmt):
            params = stmt.compile().params
            pair = (params["consumer"], params["event_key"])
            if pair in consumed:
                return None
            consumed[pair] = params.get("status", "processing")
            return params["event_key"]

        async def execute(self, stmt):
            sql = str(stmt).upper()
            params = stmt.compile().params
            consumer = next((v for k, v in params.items() if "consumer" in k), None)
            event_key = next((v for k, v in params.items() if "event_key" in k), None)
            if consumer is None or event_key is None:
                return
            pair = (consumer, event_key)
            if sql.startswith("DELETE"):
                consumed.pop(pair, None)
            elif sql.startswith("UPDATE") and pair in consumed:
                consumed[pair] = params.get("status", "completed")

        async def commit(self):
            pass

    @asynccontextmanager
    async def fake_session_factory():
        yield FakeSession()

    calls: list[str] = []

    async def handler(msg: EventMessage) -> None:
        calls.append(msg.event_key)

    dispatcher = IdempotentEventDispatcher("test_consumer", handler, session_factory=fake_session_factory)
    msg = EventMessage(event_key="evt-dup-1", routing_key=ROUTING_RESOURCE_CLEANUP_REQUESTED, payload={})

    await dispatcher(msg)
    await dispatcher(msg)
    await dispatcher(msg)
    assert calls == ["evt-dup-1"]

    # 首次执行抛异常时应释放占位，允许后续重试成功执行一次
    flaky_calls = 0

    async def flaky_handler(m: EventMessage) -> None:
        nonlocal flaky_calls
        flaky_calls += 1
        if flaky_calls == 1:
            raise RuntimeError("transient error")

    flaky_dispatcher = IdempotentEventDispatcher("flaky", flaky_handler, session_factory=fake_session_factory)
    flaky_msg = EventMessage(event_key="evt-retry-ok", routing_key=ROUTING_RESOURCE_CLEANUP_REQUESTED, payload={})

    with pytest.raises(RuntimeError, match="transient error"):
        await flaky_dispatcher(flaky_msg)
    assert ("flaky", "evt-retry-ok") not in consumed

    await flaky_dispatcher(flaky_msg)
    await flaky_dispatcher(flaky_msg)
    assert flaky_calls == 2
    assert consumed.get(("flaky", "evt-retry-ok")) == "completed"


@pytest.mark.asyncio
async def test_outbox_relay_publishes_and_backs_off_on_broker_failure():
    base_time = datetime(2026, 12, 12, 10, 0, 0, tzinfo=timezone.utc)
    row = OutboxEvent(
        id=uuid4(),
        event_key="outbox-1",
        routing_key=ROUTING_RESOURCE_CLEANUP_REQUESTED,
        payload={"doc_ids": ["doc-1"]},
        status="pending",
        attempts=0,
        last_error=None,
        available_at=base_time,
        published_at=None,
        created_at=base_time,
    )
    rows = [row]

    class FakeScalars:
        def __init__(self, items):
            self._items = items

        def all(self):
            return list(self._items)

    class FakeSession:
        def __init__(self, now_ref: list[datetime]):
            self._now_ref = now_ref

        async def scalars(self, stmt):
            due = [
                r for r in rows
                if (r.status == "pending" and r.available_at <= self._now_ref[0])
                or (r.status == "processing" and r.locked_until is not None and r.locked_until <= self._now_ref[0])
            ]
            return FakeScalars(due)

        async def execute(self, stmt):
            params = stmt.compile().params
            target_ids = None
            for k, v in params.items():
                if "id" in k:
                    target_ids = set(v) if isinstance(v, (list, tuple, set)) else {v}
                    break
            for r in rows:
                if target_ids is None or r.id in target_ids:
                    for field_name in ("status", "attempts", "last_error", "available_at", "published_at", "locked_until"):
                        if field_name in params:
                            setattr(r, field_name, params[field_name])

        async def commit(self):
            pass

    now_ref = [base_time]

    @asynccontextmanager
    async def fake_session_factory():
        yield FakeSession(now_ref)

    broker = InMemoryEventBroker()
    await broker.connect()
    broker.publish_failures_remaining = 1
    broker.publish_error = ConnectionError("rabbitmq unreachable")

    relay = OutboxRelay(
        broker,
        session_factory=fake_session_factory,
        base_backoff_seconds=5.0,
        max_publish_attempts=3,
    )

    # 第 1 次发布失败：attempts=1，退避 5s，仍为 pending
    count = await relay.publish_once(now=base_time)
    assert count == 0
    assert row.status == "pending"
    assert row.attempts == 1
    assert "rabbitmq unreachable" in (row.last_error or "")
    assert row.available_at == base_time + timedelta(seconds=5)

    # 退避期内不会重复拉取
    now_ref[0] = base_time + timedelta(seconds=3)
    assert await relay.publish_once(now=now_ref[0]) == 0

    # 退避期后重试成功：标记为 published 并记录 published_at
    now_ref[0] = base_time + timedelta(seconds=6)
    count = await relay.publish_once(now=now_ref[0])
    assert count == 1
    assert row.status == "published"
    assert row.published_at == now_ref[0]
    assert row.last_error is None
    assert len(broker.published) == 1
    assert broker.published[0].event_key == "outbox-1"


@pytest.mark.asyncio
async def test_upload_and_delete_document_never_hold_for_update_during_external_io(monkeypatch):
    kb_id = uuid4()
    doc_id = uuid4()
    lock_held = False
    observed_locks_during_io: list[tuple[str, bool]] = []
    outbox_captured: list[tuple[str, str, dict]] = []

    class FakeStorage:
        async def put_file(self, key, path, *, content_type=""):
            observed_locks_during_io.append(("minio_put", lock_held))
            return f"minio://knowledge-documents/{key}"

        async def delete_object(self, uri):
            observed_locks_during_io.append(("minio_delete_object", lock_held))

        async def delete_prefix(self, prefix):
            observed_locks_during_io.append(("minio_delete_prefix", lock_held))

    class FakeRepo:
        async def get_owned_kb(self, user_id, target_kb_id, *, lock=False):
            nonlocal lock_held
            if lock:
                lock_held = True
            return SimpleNamespace(id=target_kb_id, user_id=user_id, embedding_model="emb-1")

        async def create_document(self, doc, *, outbox_event=None):
            nonlocal lock_held
            doc.parent_chunks = 0
            doc.child_chunks = 0
            doc.created_at = datetime.now(timezone.utc)
            if outbox_event is not None:
                outbox_captured.append(outbox_event)
            lock_held = False
            return doc

        async def get_owned_doc(self, user_id, target_doc_id, *, lock=False):
            nonlocal lock_held
            if lock:
                lock_held = True
            return SimpleNamespace(
                id=target_doc_id,
                kb_id=kb_id,
                user_id=user_id,
                status="ready",
                storage_path=f"minio://knowledge-documents/{user_id}/{kb_id}/{target_doc_id}.md",
            )

        async def latest_job(self, target_doc_id):
            return SimpleNamespace(embedding_model="emb-1")

        async def list_vector_generations_for_doc(self, target_doc_id):
            return []

        async def delete_document(self, doc, *, outbox_event=None):
            nonlocal lock_held
            if outbox_event is not None:
                outbox_captured.append(outbox_event)
            # 模拟事务 commit 释放 FOR UPDATE 行锁
            lock_held = False

    class FakeMilvusStore:
        async def delete_by_expr(self, expr: str):
            observed_locks_during_io.append(("milvus_delete", lock_held))

    fake_catalog = SimpleNamespace(embedding_index_key=lambda model_name: "idx-1")
    monkeypatch.setattr(document_service, "get_object_storage", lambda: FakeStorage())
    monkeypatch.setattr(vector_cleanup, "get_user_catalog", AsyncMock(return_value=fake_catalog))
    monkeypatch.setattr(vector_cleanup, "get_embedding_store", AsyncMock(return_value=FakeMilvusStore()))

    svc = document_service.KnowledgeDocumentService(FakeRepo(), resolve_mineru_token=AsyncMock(return_value=""))

    # 1. RABBITMQ_ENABLED=False 模式：上传与删除的 MinIO/Milvus 外部 I/O 均不得持有 FOR UPDATE 锁
    monkeypatch.setattr(settings.rabbitmq, "enabled", False)
    await svc.upload_document(1, kb_id, UploadFile(filename="notes.md", file=io.BytesIO(b"# hi")))
    await svc.delete_document(1, SimpleNamespace(doc_id=doc_id))
    assert observed_locks_during_io == [
        ("minio_put", False),
        ("milvus_delete", False),
        ("minio_delete_object", False),
        ("minio_delete_prefix", False),
    ]

    # 2. RABBITMQ_ENABLED=True 模式：上传写入 knowledge.ingest.requested，删除原子写 resource.cleanup.requested 且零外部 I/O
    observed_locks_during_io.clear()
    outbox_captured.clear()
    monkeypatch.setattr(settings.rabbitmq, "enabled", True)
    await svc.upload_document(1, kb_id, UploadFile(filename="notes2.md", file=io.BytesIO(b"# hi2")))
    await svc.delete_document(1, SimpleNamespace(doc_id=doc_id))

    assert observed_locks_during_io == [("minio_put", False)]
    assert len(outbox_captured) == 1
    assert outbox_captured[0][1] == ROUTING_RESOURCE_CLEANUP_REQUESTED
    cleanup_payload = outbox_captured[0][2]
    assert cleanup_payload["doc_ids"] == [str(doc_id)]
    assert len(cleanup_payload["minio_uris"]) == 1
    assert len(cleanup_payload["milvus_collections"]) == 1


@pytest.mark.asyncio
async def test_mq_handlers_resource_cleanup_ingest_and_compliance(monkeypatch):
    deleted_vectors: list[tuple[str, str]] = []
    deleted_objects: list[str] = []
    deleted_prefixes: list[str] = []

    async def fake_delete_vectors(col: str, expr: str):
        deleted_vectors.append((col, expr))

    fake_storage = SimpleNamespace(
        delete_object=AsyncMock(side_effect=lambda uri, **_kw: deleted_objects.append(uri)),
        delete_prefix=AsyncMock(side_effect=lambda prefix, **_kw: deleted_prefixes.append(prefix)),
    )
    monkeypatch.setattr("app.infra.mq.handlers.delete_vectors_for_collection", fake_delete_vectors)
    monkeypatch.setattr("app.infra.mq.handlers.get_object_storage", lambda: fake_storage)

    await handle_resource_cleanup(
        EventMessage(
            event_key="cleanup-1",
            routing_key=ROUTING_RESOURCE_CLEANUP_REQUESTED,
            payload={
                "milvus_collections": ["col_a", "col_b"],
                "doc_ids": ["d-123"],
                "minio_uris": ["minio://knowledge-documents/1/kb/d-123.md"],
                "minio_prefixes": ["_checkpoints/d-123/"],
            },
        )
    )
    assert deleted_vectors == [
        ("col_a", 'doc_id == "d-123"'),
        ("col_b", 'doc_id == "d-123"'),
    ]
    assert deleted_objects == ["minio://knowledge-documents/1/kb/d-123.md"]
    assert deleted_prefixes == ["_checkpoints/d-123/"]

    # knowledge.ingest.requested 处理器唤醒入库事件
    wake = asyncio.Event()
    ingest_handler = make_knowledge_ingest_handler(wake=wake)
    await ingest_handler(
        EventMessage(
            event_key="ingest-1",
            routing_key=ROUTING_KNOWLEDGE_INGEST_REQUESTED,
            payload={"doc_id": "d-123", "stage": "queued"},
        )
    )
    assert wake.is_set() is True

    # chat.compliance.check 处理器调用合规策略
    reviewed: list[str] = []

    class FakeReviewStrategy:
        async def __call__(self, **kwargs):
            reviewed.append(kwargs.get("candidate_text", ""))
            return SimpleNamespace(passed=True, comment="ok", categories=[])

    await handle_chat_compliance_check(
        EventMessage(
            event_key="comp-1",
            routing_key=ROUTING_CHAT_COMPLIANCE_CHECK,
            payload={
                "run_id": "run-1",
                "thread_id": str(uuid4()),
                "user_query": "你好",
                "reply_text": "你好，请问有什么可以帮您？",
                "target_message_id": "msg-1",
            },
        ),
        review_strategy=FakeReviewStrategy(),  # type: ignore[arg-type]
    )
    assert len(reviewed) == 1


def test_outbox_sql_migration_and_init_schema_parity():
    repo_root = Path(__file__).resolve().parents[2]
    migration_sql = (repo_root / "deploy/postgres/migrations/002_outbox_and_mq.sql").read_text(encoding="utf-8")
    init_sql = (repo_root / "deploy/postgres/init/01-schema.sql").read_text(encoding="utf-8")

    for sql in (migration_sql, init_sql):
        assert "CREATE SCHEMA IF NOT EXISTS infra;" in sql
        assert "infra.outbox_events" in sql
        assert "idx_outbox_pending" in sql
        assert "infra.consumed_events" in sql
