"""阶段 2 单元测试：高 ROI 业务 MQ 接入、非 MQ 剩余 P1 缺陷修复与资源泄漏收口。"""

from __future__ import annotations

import asyncio
from collections import OrderedDict
from contextlib import asynccontextmanager
from datetime import datetime, timezone
import io
import json
import time
from types import SimpleNamespace
from unittest.mock import AsyncMock, Mock, patch
from uuid import uuid4

from fastapi import UploadFile
import pytest

from app.bootstrap import _build_pg_notification_mux
from app.core.config import settings
from app.core.exceptions import ConflictError
import app.infra.milvus as milvus_mod
from app.infra.mq import (
    EventMessage,
    ROUTING_KNOWLEDGE_INGEST_REQUESTED,
    ROUTING_RESOURCE_CLEANUP_REQUESTED,
)
from app.infra.speech import LOCAL_ONNX_TTS_MODEL_ID
import app.modules.app_updates.service as app_updates_service_mod
from app.modules.app_updates.service import AndroidReleaseHub, AndroidReleasePayload
from app.modules.auth.models import User
from app.modules.auth.sessions import REVOCATION_CHANNEL
from app.modules.auth.streams import SessionRevocations
from app.modules.console.users_repository import ConsoleUsersRepository
from app.modules.knowledge import document_service, repository as kb_repo_mod, service as kb_service, vector_cleanup
from app.modules.knowledge.mq_handlers import make_knowledge_ingest_handler
from app.modules.knowledge.notifications import KnowledgeNotifications, _CHANNEL as KNOWLEDGE_CHANGE_CHANNEL
from app.modules.knowledge.repository import KnowledgeRepository
from app.modules.models.repository import CHANGE_CHANNEL as MODEL_CATALOG_CHANNEL
from app.modules.voice import package_store as package_store_mod, service as voice_service_mod
from app.modules.voice.package_store import VoicePackageStore
from app.modules.voice.service import VoiceService


# ---------------------------------------------------------------------------
# 1. 知识库入库事件对称性与非 MQ 删除回退加固
# ---------------------------------------------------------------------------


@pytest.mark.asyncio
async def test_upload_document_does_not_emit_ingest_outbox_even_when_rabbitmq_enabled(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    kb_id = uuid4()
    outbox_captured: list[object] = []

    class FakeStorage:
        async def put_file(self, key: str, _path, *, content_type: str = "") -> str:
            return f"minio://knowledge-documents/{key}"

        async def delete_object(self, _uri: str) -> None:
            pass

    class FakeRepo:
        async def get_owned_kb(self, user_id: int, target_kb_id, *, lock: bool = False):
            assert lock is False
            return SimpleNamespace(id=target_kb_id, user_id=user_id, embedding_model="emb-1")

        async def create_document(self, doc, *, outbox_event=None):
            doc.parent_chunks = 0
            doc.child_chunks = 0
            doc.created_at = datetime.now(timezone.utc)
            if outbox_event is not None:
                outbox_captured.append(outbox_event)
            return doc

    monkeypatch.setattr(settings.rabbitmq, "enabled", True)
    monkeypatch.setattr(document_service, "get_object_storage", lambda: FakeStorage())

    svc = document_service.KnowledgeDocumentService(
        FakeRepo(),  # type: ignore[arg-type]
        resolve_mineru_token=AsyncMock(return_value=""),
    )
    item = await svc.upload_document(7, kb_id, UploadFile(filename="guide.md", file=io.BytesIO(b"# hello")))
    assert item.status == "uploaded"
    assert outbox_captured == []


@pytest.mark.asyncio
async def test_queue_reindex_for_model_enqueues_outbox_in_same_tx(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    kb_id = uuid4()
    doc1 = uuid4()
    doc2 = uuid4()
    catalog_id = uuid4()

    class _FakeResult:
        def all(self):
            return [
                (7, 101, doc1, kb_id),
                (7, 102, doc2, kb_id),
            ]

    class _FakeSession:
        async def execute(self, _stmt, _params=None):
            return _FakeResult()

    outbox_calls: list[dict[str, object]] = []

    async def fake_enqueue(session, *, event_key: str, routing_key: str, payload: dict):
        outbox_calls.append(
            {"session": session, "event_key": event_key, "routing_key": routing_key, "payload": payload}
        )

    monkeypatch.setattr(settings.rabbitmq, "enabled", True)
    monkeypatch.setattr(kb_repo_mod, "enqueue_outbox_event", fake_enqueue)
    monkeypatch.setattr(kb_repo_mod, "notify_ingestion_queued", AsyncMock())
    monkeypatch.setattr(kb_repo_mod, "notify_ingestion_change", AsyncMock())

    session = _FakeSession()
    repo = KnowledgeRepository(session)  # type: ignore[arg-type]
    count = await repo.queue_reindex_for_model("emb-v2", catalog_id, user_id=7)

    assert count == 2
    assert len(outbox_calls) == 1
    call = outbox_calls[0]
    assert call["session"] is session
    assert call["routing_key"] == ROUTING_KNOWLEDGE_INGEST_REQUESTED
    payload = call["payload"]
    assert isinstance(payload, dict)
    assert payload["kb_id"] == str(kb_id)
    assert payload["job_ids"] == [101, 102]
    assert payload["doc_ids"] == [str(doc1), str(doc2)]
    assert payload["stage"] == "reindex"

    # 关闭 RabbitMQ 时不写 Outbox
    outbox_calls.clear()
    monkeypatch.setattr(settings.rabbitmq, "enabled", False)
    count_sync = await repo.queue_reindex_for_model("emb-v2", catalog_id, user_id=7)
    assert count_sync == 2
    assert outbox_calls == []


@pytest.mark.asyncio
async def test_delete_kb_non_mq_fallback_rechecks_processing_after_for_update(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    kb_id = uuid4()
    kb = SimpleNamespace(id=kb_id, user_id=1, embedding_model="emb-1")
    ready_doc = SimpleNamespace(id=uuid4(), status="ready")
    processing_doc = SimpleNamespace(id=ready_doc.id, status="processing")
    list_calls = 0
    pg_deleted = False

    class FakeRepo:
        async def get_owned_kb(self, _user_id: int, _kb_id, *, lock: bool = False):
            return kb

        async def list_docs_by_kb(self, _kb_id):
            nonlocal list_calls
            list_calls += 1
            # 第 1 次无锁预检返回 ready；在无锁清理 Milvus 期间并发进入 processing；二次加锁复检应拦住
            return [ready_doc] if list_calls == 1 else [processing_doc]

        async def list_vector_generations_for_kb(self, _kb_id):
            return []

        async def delete_kb(self, _target):
            nonlocal pg_deleted
            pg_deleted = True

    monkeypatch.setattr(settings.rabbitmq, "enabled", False)
    monkeypatch.setattr(kb_service, "delete_vectors_before_pg", AsyncMock())

    svc = kb_service.KnowledgeService.__new__(kb_service.KnowledgeService)
    svc.repo = FakeRepo()  # type: ignore[assignment]

    with pytest.raises(ConflictError) as exc:
        await svc.delete_knowledge_base(1, SimpleNamespace(kb_id=kb_id))
    assert exc.value.code == "DOCUMENT_INGESTION_ACTIVE"
    assert list_calls == 2
    assert pg_deleted is False


@pytest.mark.asyncio
async def test_knowledge_ingest_mq_handler_supports_batch_jobs_and_ignores_uploaded() -> None:
    wake = asyncio.Event()
    processed_jobs: list[int] = []

    async def process_job(job_id: int) -> bool:
        processed_jobs.append(job_id)
        return True

    handler = make_knowledge_ingest_handler(wake=wake, process_job=process_job)

    # 仅上传阶段消息应被安全忽略
    await handler(
        EventMessage(
            event_key="evt-up",
            routing_key=ROUTING_KNOWLEDGE_INGEST_REQUESTED,
            payload={"doc_id": "d1", "stage": "uploaded"},
        )
    )
    assert wake.is_set() is False
    assert processed_jobs == []

    # 批量 job_ids 触发 wake 并按 job_id 执行
    await handler(
        EventMessage(
            event_key="evt-reindex",
            routing_key=ROUTING_KNOWLEDGE_INGEST_REQUESTED,
            payload={"kb_id": "kb-1", "job_ids": [11, 12], "stage": "reindex"},
        )
    )
    assert wake.is_set() is True
    assert processed_jobs == [11, 12]

    # 兼容 process_next 模式：按 job_ids 数量领取，返回 False 时提前终止
    calls = 0

    async def process_next() -> bool:
        nonlocal calls
        calls += 1
        return calls < 2

    next_handler = make_knowledge_ingest_handler(process_next=process_next)
    await next_handler(
        EventMessage(
            event_key="evt-next",
            routing_key=ROUTING_KNOWLEDGE_INGEST_REQUESTED,
            payload={"job_ids": [1, 2, 3], "stage": "reindex"},
        )
    )
    assert calls == 2


# ---------------------------------------------------------------------------
# 2. 高 ROI 业务接入 resource.cleanup.requested
# ---------------------------------------------------------------------------


@pytest.mark.asyncio
async def test_delete_user_enqueues_outbox_in_same_tx_when_rabbitmq_enabled(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    doc_id = uuid4()
    kb_id = str(uuid4())
    cat_id = str(uuid4())
    doc_uri = f"minio://knowledge-documents/99/{kb_id}/{doc_id}.pdf"
    voice_uri = "minio://voice-models/99/v1.zip"
    events_order: list[str] = []
    captured_outbox: list[dict[str, object]] = []

    class _FakeResult:
        def __init__(self, rows):
            self._rows = rows

        def all(self):
            return self._rows

    class _FakeSession:
        async def execute(self, stmt, _params=None):
            sql = str(stmt)
            if "FROM conversation.threads" in sql:
                return _FakeResult([("tid-1",)])
            if "FROM knowledge.documents" in sql:
                return _FakeResult([(doc_id, doc_uri)])
            if "FROM knowledge.bases" in sql:
                return _FakeResult([(kb_id,)])
            if "FROM identity.voice_profiles" in sql:
                return _FakeResult([(voice_uri,)])
            if "FROM knowledge.ingestion_jobs" in sql:
                return _FakeResult([("emb-1", cat_id)])
            return _FakeResult([])

        async def delete(self, _obj):
            events_order.append("delete_user")

        async def commit(self):
            events_order.append("commit")

    async def fake_enqueue(session, *, event_key: str, routing_key: str, payload: dict):
        events_order.append("enqueue_outbox")
        captured_outbox.append(
            {"session": session, "event_key": event_key, "routing_key": routing_key, "payload": payload}
        )

    session = _FakeSession()
    repo = ConsoleUsersRepository()
    repo.session = session  # type: ignore[assignment]
    sync_cleanup = AsyncMock()
    monkeypatch.setattr(repo, "_revoke_active_sessions_in_tx", AsyncMock(return_value=[]))
    monkeypatch.setattr(repo, "_cleanup_external_user_assets", sync_cleanup)
    monkeypatch.setattr(settings.rabbitmq, "enabled", True)

    target = User(id=99, username="alice", email="alice@example.com", password_hash="h", status="active")
    with (
        patch("app.modules.console.users_repository.enqueue_outbox_event", fake_enqueue),
        patch("app.modules.console.users_repository.cache_delete", AsyncMock()),
        patch("app.modules.console.users_repository.cache_sessions_revoked", AsyncMock()),
    ):
        await repo.delete_user(target)

    # Outbox 写入必须发生在 commit 之前（同一数据库事务），且不再同步阻塞清理外部资产
    assert events_order == ["delete_user", "enqueue_outbox", "commit"]
    sync_cleanup.assert_not_awaited()
    assert len(captured_outbox) == 1
    assert captured_outbox[0]["routing_key"] == ROUTING_RESOURCE_CLEANUP_REQUESTED
    payload = captured_outbox[0]["payload"]
    assert isinstance(payload, dict)
    assert set(payload["minio_uris"]) == {doc_uri, voice_uri}
    assert f"99/{kb_id}/" in payload["minio_prefixes"]
    assert payload["kb_ids"] == [kb_id]
    assert payload["milvus_targets"] == [{"kb_id": kb_id, "vector_generation": None}]
    assert len(payload["milvus_collections"]) == 1

    # 关闭 RabbitMQ 时保留同步回退路径
    captured_outbox.clear()
    monkeypatch.setattr(settings.rabbitmq, "enabled", False)
    with (
        patch("app.modules.console.users_repository.enqueue_outbox_event", fake_enqueue),
        patch("app.modules.console.users_repository.cache_delete", AsyncMock()),
        patch("app.modules.console.users_repository.cache_sessions_revoked", AsyncMock()),
    ):
        await repo.delete_user(target)

    assert captured_outbox == []
    sync_cleanup.assert_awaited_once()


@pytest.mark.asyncio
async def test_delete_voice_enqueues_minio_cleanup_in_same_tx_when_rabbitmq_enabled(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    voice_id = uuid4()
    minio_uri = f"minio://voice-models/42/{voice_id}.zip"
    profile = SimpleNamespace(id=voice_id, model_id=LOCAL_ONNX_TTS_MODEL_ID, upstream_voice_id=minio_uri)
    order: list[str] = []
    outbox_calls: list[dict[str, object]] = []

    class FakeSession:
        async def commit(self):
            order.append("commit")

    session = FakeSession()
    repo = SimpleNamespace(
        get_owned=AsyncMock(return_value=profile),
        delete=AsyncMock(side_effect=lambda *_a: order.append("db_delete") or True),
    )

    @asynccontextmanager
    async def fake_open_session():
        yield session

    async def fake_enqueue(s, *, event_key: str, routing_key: str, payload: dict):
        assert s is session
        order.append("enqueue_outbox")
        outbox_calls.append({"event_key": event_key, "routing_key": routing_key, "payload": payload})

    cleanup_mock = AsyncMock()
    pkg_store = SimpleNamespace(cleanup=cleanup_mock)

    monkeypatch.setattr(settings.rabbitmq, "enabled", True)
    monkeypatch.setattr(voice_service_mod, "open_session", fake_open_session)
    monkeypatch.setattr(voice_service_mod, "VoiceProfileRepository", Mock(return_value=repo))
    monkeypatch.setattr(voice_service_mod, "enqueue_outbox_event", fake_enqueue)

    svc = VoiceService(package_store=pkg_store)  # type: ignore[arg-type]
    resp = await svc.delete(42, voice_id)

    assert resp.remote_deleted is True
    assert order == ["db_delete", "enqueue_outbox", "commit"]
    assert len(outbox_calls) == 1
    assert outbox_calls[0]["routing_key"] == ROUTING_RESOURCE_CLEANUP_REQUESTED
    assert outbox_calls[0]["payload"]["minio_uris"] == [minio_uri]  # type: ignore[index]
    # 远端 MinIO 交由 Outbox Worker，本地仅传 None 执行轻量 cache/ 目录清理
    cleanup_mock.assert_awaited_once_with(42, voice_id, None)


# ---------------------------------------------------------------------------
# 3. 非 MQ 剩余 P1 缺陷与连接/内存泄漏收口
# ---------------------------------------------------------------------------


@pytest.mark.asyncio
async def test_voice_config_refresh_pending_no_write_lock_concurrent_and_timeout_safe(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    v_fast = uuid4()
    v_slow = uuid4()
    profiles = [
        SimpleNamespace(id=v_fast, model_id="tts-cloud", name="fast", upstream_voice_id="u-fast", status="pending"),
        SimpleNamespace(id=v_slow, model_id="tts-cloud", name="slow", upstream_voice_id="u-slow", status="pending"),
    ]
    updated_profiles = [
        SimpleNamespace(id=v_fast, model_id="tts-cloud", name="fast", upstream_voice_id="u-fast", status="ready"),
        SimpleNamespace(id=v_slow, model_id="tts-cloud", name="slow", upstream_voice_id="u-slow", status="pending"),
    ]

    lock_for_speech_mock = AsyncMock()
    resolve_speech_mock = AsyncMock(
        return_value=SimpleNamespace(id="tts-cloud", upstream_name="cosyvoice", base_url="https://x", api_key="k")
    )
    finish_enrollment_mock = AsyncMock()

    class FakeSession:
        async def commit(self):
            pass

    @asynccontextmanager
    async def fake_open_session():
        yield FakeSession()

    def make_repo(_session):
        return SimpleNamespace(
            get_owned=AsyncMock(side_effect=lambda _u, vid: next(p for p in profiles if p.id == vid)),
            finish_enrollment=finish_enrollment_mock,
            list_owned=AsyncMock(return_value=updated_profiles),
        )

    def make_catalog(_session):
        return SimpleNamespace(
            lock_for_speech=lock_for_speech_mock,
            resolve_speech_model=resolve_speech_mock,
        )

    class FakeProvider:
        async def voice_status(self, upstream_id: str):
            if upstream_id == "u-fast":
                await asyncio.sleep(0.05)
                return "ready"
            await asyncio.sleep(0.5)  # 触发超时
            return "ready"

    monkeypatch.setattr(voice_service_mod, "_PENDING_STATUS_TIMEOUT_SECONDS", 0.15)
    monkeypatch.setattr(voice_service_mod, "open_session", fake_open_session)
    monkeypatch.setattr(voice_service_mod, "VoiceProfileRepository", make_repo)
    monkeypatch.setattr(voice_service_mod, "ModelCatalogService", make_catalog)
    monkeypatch.setattr(voice_service_mod, "_provider", lambda _m: FakeProvider())

    svc = VoiceService()
    started = time.monotonic()
    await svc._refresh_pending(42, profiles)  # type: ignore[arg-type]
    elapsed = time.monotonic() - started

    # 1. 只读路径禁止调用 lock_for_speech 获取写锁
    lock_for_speech_mock.assert_not_awaited()
    # 2. 并发探测且受超时保护（远小于串行 0.55s）
    assert elapsed < 0.35
    # 3. 成功的音色落库为 ready，超时音色安全保留原 pending 状态
    finish_enrollment_mock.assert_awaited_once_with(42, v_fast, "ready")
    assert profiles[0].status == "ready"
    assert profiles[1].status == "pending"


@pytest.mark.asyncio
async def test_voice_package_store_cleanup_pops_extract_lock(monkeypatch: pytest.MonkeyPatch) -> None:
    voice_id = uuid4()
    storage = SimpleNamespace(delete_object=AsyncMock())
    monkeypatch.setattr(package_store_mod, "remove_onnx_voice_dir", Mock())

    store = VoicePackageStore(get_storage=lambda: storage)
    lock = store._get_extract_lock((7, voice_id))
    assert (7, voice_id) in store._extract_locks
    assert isinstance(lock, asyncio.Lock)

    await store.cleanup(7, voice_id, None)
    assert (7, voice_id) not in store._extract_locks


@pytest.mark.asyncio
async def test_android_release_hub_pubsub_sync_and_no_stale_snapshot(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    rel_v1 = AndroidReleasePayload(
        build_number=10,
        version_name="1.0.10",
        title="Build 10",
        apk_url="https://github.com/WDG411/universal-agent/releases/download/v10/app.apk",
    )
    rel_v2 = AndroidReleasePayload(
        build_number=11,
        version_name="1.0.11",
        title="Build 11",
        apk_url="https://github.com/WDG411/universal-agent/releases/download/v11/app.apk",
    )

    kv: dict[str, str] = {}
    published_channels: list[tuple[str, str]] = []
    pubsub_queue: asyncio.Queue[dict[str, object]] = asyncio.Queue()

    class FakeRedis:
        async def get(self, key: str):
            return kv.get(key)

        async def set(self, key: str, value: str, ex: int | None = None):
            kv[key] = value

        async def publish(self, channel: str, message: str):
            published_channels.append((channel, message))
            await pubsub_queue.put({"type": "message", "channel": channel, "data": message})

    class FakePubSub:
        async def subscribe(self, _channel: str):
            pass

        async def listen(self):
            while True:
                item = await pubsub_queue.get()
                yield item

        async def aclose(self):
            pass

    class FakeBlockingRedis:
        def pubsub(self):
            return FakePubSub()

    monkeypatch.setattr(app_updates_service_mod, "get_redis", lambda: FakeRedis())
    monkeypatch.setattr(app_updates_service_mod, "get_blocking_redis", lambda: FakeBlockingRedis())

    hub_a = AndroidReleaseHub()
    hub_b = AndroidReleaseHub()

    # 场景 A：hub_b 未启 Pub/Sub 监听时，先缓存 v1，再由 hub_a 发布 v2；hub_b.get_latest() 不应永久返回陈旧 v1
    hub_b._latest = rel_v1
    await hub_a.publish(rel_v2)
    assert len(published_channels) == 1
    assert published_channels[0][0].endswith("app:android_release:updated")
    latest_b = await hub_b.get_latest()
    assert latest_b is not None and latest_b.build_number == 11

    # 场景 B：hub_b 启动 Pub/Sub 监听后，收到跨实例更新消息自动刷新 self._latest 并唤醒 SSE 订阅者
    rel_v3 = AndroidReleasePayload(
        build_number=12,
        version_name="1.0.12",
        title="Build 12",
        apk_url="https://github.com/WDG411/universal-agent/releases/download/v12/app.apk",
    )
    # 清空先前队列残留
    while not pubsub_queue.empty():
        pubsub_queue.get_nowait()

    await hub_b.start()
    try:
        with hub_b.subscribe() as pending:
            await hub_a.publish(rel_v3)
            await asyncio.wait_for(pending.wait(), timeout=2.0)
            assert hub_b._latest is not None
            assert hub_b._latest.build_number == 12
    finally:
        await hub_b.stop()
        assert hub_b._listen_task is None
        assert hub_b._redis_listening is False


@pytest.mark.asyncio
async def test_bootstrap_pg_notification_mux_multiplexes_all_three_channels() -> None:
    knowledge_notifications = KnowledgeNotifications()
    session_revocations = SessionRevocations()
    mux = _build_pg_notification_mux(knowledge_notifications, session_revocations)

    assert set(mux._handlers.keys()) == {
        KNOWLEDGE_CHANGE_CHANNEL,
        REVOCATION_CHANNEL,
        MODEL_CATALOG_CHANNEL,
    }

    sid = uuid4()
    with knowledge_notifications.subscribe(7) as kb_evt, session_revocations.subscribe(sid) as rev_evt:
        await mux._handle_notify(KNOWLEDGE_CHANGE_CHANNEL, "7")
        await mux._handle_notify(REVOCATION_CHANNEL, str(sid))
        assert kb_evt.is_set() is True
        assert rev_evt.is_set() is True


def test_milvus_stores_lru_evicts_and_safely_closes_oldest(monkeypatch: pytest.MonkeyPatch) -> None:
    closed: list[str] = []

    class FakeMilvusChildStore:
        def __init__(self, *, collection_name: str, uri: str, embedding) -> None:
            self.collection_name = collection_name
            self.uri = uri
            self.embedding = embedding

        def close(self) -> None:
            closed.append(self.collection_name)
            if self.collection_name.endswith("fail"):
                raise RuntimeError("grpc close error")

    class FakeCatalog:
        def __init__(self, suffix: str) -> None:
            self._suffix = suffix

        def embedding_index_key(self, model_name: str) -> str:
            return f"idx-{model_name}-{self._suffix}"

        def embedding_connection_key(self, model_name: str) -> bytes:
            return f"conn-{model_name}-{self._suffix}".encode()

        def get_embedding(self, _model_name: str):
            return object()

    monkeypatch.setattr(milvus_mod, "MAX_CACHED_STORES", 2)
    monkeypatch.setattr(milvus_mod, "_stores", OrderedDict())
    monkeypatch.setattr(milvus_mod, "MilvusChildStore", FakeMilvusChildStore)

    s1 = milvus_mod._get_model_store("m1", catalog=FakeCatalog("1"))  # type: ignore[arg-type]
    s2 = milvus_mod._get_model_store("m2", catalog=FakeCatalog("2"))  # type: ignore[arg-type]
    # 访问 s1 使其成为最近使用，淘汰目标应为 s2
    assert milvus_mod._get_model_store("m1", catalog=FakeCatalog("1")) is s1  # type: ignore[arg-type]
    s3 = milvus_mod._get_model_store("m3", catalog=FakeCatalog("3"))  # type: ignore[arg-type]

    assert len(milvus_mod._stores) == 2
    assert s2.collection_name in closed
    assert s1.collection_name not in closed
    assert s3.collection_name not in closed
