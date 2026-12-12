"""针对全量审计 P0 修复与并发/性能深度优化的单元测试集合。"""

from __future__ import annotations

import asyncio
from contextlib import asynccontextmanager, contextmanager
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock, MagicMock
from uuid import uuid4

import httpx
import pytest
from sqlalchemy.dialects import postgresql

from app.core.config import settings
from app.core.exceptions import ApplicationError
from app.infra import analytics as analytics_infra
from app.infra import checkpointer as checkpointer_infra
from app.infra import milvus as milvus_infra
from app.infra.llm import ModelRegistry
from app.infra.speech import DashScopeSpeech, SpeechProviderError
from app.infra.speech.providers import gptsovits
from app.infra.speech.providers.base import TtsRequest
from app.modules.auth.sessions import AccessIdentity
from app.modules.knowledge.model_reference_guard import KnowledgeReferenceGuard
from app.modules.knowledge.repository import KnowledgeRepository
from app.modules.models import catalog_sync
from app.modules.models.repository import ModelCatalogRepository
from app.modules.runs import router as runs_router
from app.modules.voice import pipeline as voice_pipeline
from app.modules.voice import webrtc_session


@pytest.mark.asyncio
async def test_clear_model_references_clears_embedding_fixes_started_at_and_fails_docs() -> None:
    executed_sql: list[str] = []
    affected_doc_id = uuid4()

    class _ScalarResult:
        def __init__(self, items):
            self._items = items

        def scalars(self):
            return iter(self._items)

    class _FakeSession:
        async def execute(self, stmt):
            sql = str(stmt.compile(dialect=postgresql.dialect()))
            executed_sql.append(sql)
            if "UPDATE knowledge.ingestion_jobs" in sql:
                return _ScalarResult([affected_doc_id])
            return _ScalarResult([])

        async def scalars(self, stmt):
            sql = str(stmt.compile(dialect=postgresql.dialect()))
            executed_sql.append(sql)
            return []

    session = _FakeSession()
    repo = ModelCatalogRepository(session)  # type: ignore[arg-type]
    await repo.clear_model_references(["emb-1"], user_id=42)
    assert any("DELETE FROM model_catalog.role_bindings" in s for s in executed_sql)
    assert not any("knowledge." in s for s in executed_sql)

    guard = KnowledgeReferenceGuard(session)  # type: ignore[arg-type]
    await guard.clear_references(42, ["emb-1"])

    assert any("UPDATE knowledge.bases SET embedding_model=" in s for s in executed_sql)
    job_updates = [s for s in executed_sql if "UPDATE knowledge.ingestion_jobs" in s]
    assert len(job_updates) == 1
    assert "coalesce(knowledge.ingestion_jobs.started_at, now())" in job_updates[0]
    assert "RETURNING knowledge.ingestion_jobs.doc_id" in job_updates[0]

    doc_updates = [s for s in executed_sql if "UPDATE knowledge.documents" in s]
    assert len(doc_updates) == 1
    assert "status=" in doc_updates[0]
    assert "knowledge.documents.status = " in doc_updates[0]


@pytest.mark.asyncio
async def test_queue_reindex_for_model_matches_latest_succeeded_job_and_scopes_user(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    captured_sql: list[str] = []
    captured_params: list[dict] = []

    class _Result:
        def scalars(self):
            return iter([7])

    class _FakeSession:
        async def execute(self, stmt, params=None):
            captured_sql.append(str(stmt))
            captured_params.append(dict(params or {}))
            return _Result()

    notify_q = AsyncMock()
    notify_c = AsyncMock()
    monkeypatch.setattr("app.modules.knowledge.repository.notify_ingestion_queued", notify_q)
    monkeypatch.setattr("app.modules.knowledge.repository.notify_ingestion_change", notify_c)

    repo = KnowledgeRepository(_FakeSession())  # type: ignore[arg-type]
    catalog_id = uuid4()
    count = await repo.queue_reindex_for_model("emb-v2", catalog_id, user_id=7)

    assert count == 1
    sql = captured_sql[0]
    assert "prior.embedding_model = :model_id" in sql
    assert "kb.embedding_model" not in sql
    assert "AND d.user_id = :user_id" in sql
    assert captured_params[0]["user_id"] == 7
    assert captured_params[0]["model_id"] == "emb-v2"
    notify_q.assert_awaited_once()
    notify_c.assert_awaited_once()


@pytest.mark.asyncio
async def test_runs_router_enforces_rate_limit_before_prepare_run(monkeypatch: pytest.MonkeyPatch) -> None:
    call_order: list[str] = []

    async def fake_rate_limit(*args, **kwargs):
        call_order.append("rate_limit")
        raise ApplicationError("请求过于频繁", status_code=429, code="RATE_LIMITED")

    monkeypatch.setattr(runs_router, "enforce_rate_limit", fake_rate_limit)

    class _FakeService:
        @asynccontextmanager
        async def prepare_run(self, user_id, request):
            call_order.append("prepare_run")
            yield SimpleNamespace()

    fake_http = SimpleNamespace(app=SimpleNamespace(state=SimpleNamespace(session_revocations=None)))
    identity = AccessIdentity(user_id=1, sid=uuid4())

    for fn in (runs_router.prepare_stream_context, runs_router.prepare_resume_context):
        call_order.clear()
        gen = fn(SimpleNamespace(), fake_http, identity, _FakeService())  # type: ignore[arg-type]
        with pytest.raises(ApplicationError) as exc_info:
            await gen.__anext__()
        assert exc_info.value.status_code == 429
        assert call_order == ["rate_limit"]


@pytest.mark.asyncio
async def test_dashscope_ssrf_blocks_private_host_when_not_debug(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(settings.app, "debug", False)
    adapter = DashScopeSpeech(base_url="http://169.254.169.254", api_key="test-key")

    with pytest.raises(SpeechProviderError, match="安全策略拦截"):
        async with adapter._connection():
            pass

    with pytest.raises(SpeechProviderError):
        await adapter._post_voice({"action": "query_voice", "voice_id": "v1"})


@pytest.mark.asyncio
async def test_gptsovits_per_endpoint_lock_serializes_weight_switch_and_tts(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    gptsovits.reset_gptsovits_endpoint_state()

    def _make_voice_dir(name: str) -> Path:
        d = tmp_path / name
        d.mkdir()
        (d / f"{name}.ckpt").write_bytes(b"gpt")
        (d / f"{name}.pth").write_bytes(b"sovits")
        (d / "ref.wav").write_bytes(b"RIFF")
        (d / "ref.txt").write_text("参考文本", encoding="utf-8")
        return d

    voice_a = _make_voice_dir("voice_a")
    voice_b = _make_voice_dir("voice_b")

    events: list[str] = []

    class _FakeStreamResp:
        status_code = 200

        def __init__(self, label: str) -> None:
            self._label = label

        async def __aenter__(self):
            events.append(f"tts_start:{self._label}")
            await asyncio.sleep(0.03)
            return self

        async def __aexit__(self, *args):
            events.append(f"tts_end:{self._label}")

        async def aiter_bytes(self, chunk_size: int = 65536):
            yield self._label.encode()

    class _FakeAsyncClient:
        def __init__(self, **kwargs) -> None:
            self._last_voice = ""

        async def __aenter__(self):
            return self

        async def __aexit__(self, *args):
            return None

        async def get(self, url: str, params: dict, headers: dict):
            path = params["weights_path"]
            label = "voice_a" if "voice_a" in path else "voice_b"
            self._last_voice = label
            events.append(f"weight:{label}")
            await asyncio.sleep(0.01)
            return SimpleNamespace(status_code=200)

        def stream(self, method: str, url: str, json: dict, headers: dict):
            label = "voice_a" if json["text"] == "A" else "voice_b"
            return _FakeStreamResp(label)

    monkeypatch.setattr(gptsovits.httpx, "AsyncClient", _FakeAsyncClient)

    adapter_a = gptsovits.GptSovitsTtsAdapter(base_url="http://127.0.0.1:9880", voice_dir=voice_a)
    adapter_b = gptsovits.GptSovitsTtsAdapter(base_url="http://127.0.0.1:9880", voice_dir=voice_b)

    async def _collect(adapter, text: str) -> bytes:
        chunks = [c async for c in adapter.synthesize(TtsRequest(text=text))]
        return b"".join(chunks)

    res_a, res_b = await asyncio.gather(_collect(adapter_a, "A"), _collect(adapter_b, "B"))
    assert res_a == b"voice_a"
    assert res_b == b"voice_b"

    # 严格串行：一个音色的 weight + tts_start + tts_end 必须全部完成后，另一个音色才能切换权重
    first_end = events.index("tts_end:voice_a") if events[0].endswith("voice_a") else events.index("tts_end:voice_b")
    first_label = "voice_a" if events[0].endswith("voice_a") else "voice_b"
    second_label = "voice_b" if first_label == "voice_a" else "voice_a"
    assert all(ev.endswith(first_label) for ev in events[: first_end + 1])
    assert all(ev.endswith(second_label) for ev in events[first_end + 1 :])
    gptsovits.reset_gptsovits_endpoint_state()


@pytest.mark.asyncio
async def test_model_registry_aclose_closes_chat_embedding_and_rerank_httpx_clients() -> None:
    registry = ModelRegistry(env={})

    chat_sync = httpx.Client()
    chat_async = httpx.AsyncClient()
    emb_sync = httpx.Client()
    emb_async = httpx.AsyncClient()
    rerank_closed = False

    class _FakeChat:
        def __init__(self) -> None:
            self.http_client = chat_sync
            self.http_async_client = chat_async

    class _FakeEmb:
        def __init__(self) -> None:
            self._client = SimpleNamespace(_client=emb_sync)
            self._async_client = SimpleNamespace(_client=emb_async)

    class _FakeRerank:
        async def aclose(self) -> None:
            nonlocal rerank_closed
            rerank_closed = True

    registry.register_model("m1", _FakeChat())  # type: ignore[arg-type]
    registry._embedding.register_client("e1", _FakeEmb())  # type: ignore[arg-type]
    registry.register_reranker("r1", _FakeRerank())  # type: ignore[arg-type]

    await registry.aclose()

    assert chat_sync.is_closed
    assert chat_async.is_closed
    assert emb_sync.is_closed
    assert emb_async.is_closed
    assert rerank_closed


@pytest.mark.asyncio
async def test_catalog_sync_singleflight_and_healthy_listener_cache_reuse(monkeypatch: pytest.MonkeyPatch) -> None:
    uid = 998877
    db_hits = 0

    @asynccontextmanager
    async def fake_open_session():
        nonlocal db_hits
        db_hits += 1
        await asyncio.sleep(0.02)
        yield SimpleNamespace()

    class _FakeRepo:
        def __init__(self, session) -> None:
            pass

        async def revision(self, user_id: int):
            return SimpleNamespace(version=2)

        async def models(self, user_id: int):
            return []

        async def roles(self, user_id: int):
            return []

        async def platforms(self, user_id: int):
            return []

    from app.infra.llm import ModelRuntime

    isolated_runtime = ModelRuntime()
    monkeypatch.setattr(catalog_sync, "model_registry", isolated_runtime)
    monkeypatch.setattr(catalog_sync, "open_session", fake_open_session)
    monkeypatch.setattr(catalog_sync, "ModelCatalogRepository", _FakeRepo)
    monkeypatch.setattr(catalog_sync, "build_registry", lambda *a, **kw: ModelRegistry(env={}))
    catalog_sync.set_catalog_listener_healthy(False)

    try:
        # 并发刷新同一用户：单飞锁串行化，第二次进入时版本已 <= 缓存版本，避免重复构建
        await asyncio.gather(
            catalog_sync.refresh_model_catalog(uid),
            catalog_sync.refresh_model_catalog(uid),
        )
        assert isolated_runtime.is_cached(uid)

        # 当 LISTEN 健康且已缓存时，直接命中内存快照，不再回源 DB
        db_hits_before = db_hits
        catalog_sync.set_catalog_listener_healthy(True)
        await catalog_sync.refresh_model_catalog(uid)
        assert db_hits == db_hits_before

        # force=True 强制回源校验
        await catalog_sync.refresh_model_catalog(uid, force=True)
        assert db_hits == db_hits_before + 1
    finally:
        catalog_sync.set_catalog_listener_healthy(False)
        await isolated_runtime.aclose()


@pytest.mark.asyncio
async def test_webrtc_room_command_queue_serializes_fifo_and_handles_backpressure() -> None:
    handled: list[tuple[str, int]] = []
    in_flight = 0
    max_concurrent = 0

    async def handler(payload: dict) -> None:
        nonlocal in_flight, max_concurrent
        in_flight += 1
        max_concurrent = max(max_concurrent, in_flight)
        await asyncio.sleep(0.01)
        handled.append((payload["type"], payload["seq"]))
        in_flight -= 1

    queue = webrtc_session._RoomCommandQueue(room_name="test-room", handler=handler, maxsize=3)
    assert queue.enqueue({"type": "ping", "seq": 1}) is True
    assert queue.enqueue({"type": "ping", "seq": 2}) is True
    assert queue.enqueue({"type": "ping", "seq": 3}) is True
    assert queue.enqueue({"type": "ping", "seq": 4}) is False  # 队列满触发背压丢弃

    queue.start()
    await asyncio.sleep(0.08)
    await queue.close()

    assert max_concurrent == 1
    assert handled == [("ping", 1), ("ping", 2), ("ping", 3)]
    assert queue.enqueue({"type": "ping", "seq": 5}) is False


@pytest.mark.asyncio
async def test_webrtc_manager_evicts_oldest_room_and_disconnects_on_revocation(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    class _FakeLocalParticipant:
        def __init__(self) -> None:
            self.published: list[dict] = []

        async def publish_track(self, track) -> None:
            return None

        async def publish_data(self, raw: bytes, reliable: bool = True) -> None:
            import json

            self.published.append(json.loads(raw.decode("utf-8")))

    class _FakeRoom:
        def __init__(self) -> None:
            self.local_participant = _FakeLocalParticipant()
            self.disconnected = False

        def on(self, event_name: str):
            def _dec(fn):
                return fn

            return _dec

        async def connect(self, url: str, token: str) -> None:
            return None

        async def disconnect(self) -> None:
            self.disconnected = True

    created_rooms: list[_FakeRoom] = []

    class _FakeRtc:
        class TrackKind:
            KIND_AUDIO = 1

        @staticmethod
        def Room():
            r = _FakeRoom()
            created_rooms.append(r)
            return r

        @staticmethod
        def AudioSource(sr, ch):
            return SimpleNamespace(clear_queue=lambda: None, capture_frame=AsyncMock())

        class LocalAudioTrack:
            @staticmethod
            def create_audio_track(name, source):
                return SimpleNamespace(name=name)

    monkeypatch.setattr(webrtc_session, "_try_import_livekit_rtc", lambda: _FakeRtc)
    monkeypatch.setattr(settings.voice, "livekit_enabled", True)
    monkeypatch.setattr(settings.voice, "livekit_api_key", "devkey")
    monkeypatch.setattr(settings.jwt, "secret_key", "devsecret_longer_than_32_bytes_key!!")
    monkeypatch.setattr(settings.voice, "livekit_public_url", "wss://livekit.example.test")
    monkeypatch.setattr(settings.voice, "livekit_url", "ws://127.0.0.1:7880")

    manager = webrtc_session.LiveKitVoiceSessionManager(max_rooms_per_user=2)
    try:
        s1 = await manager.create_session(
            user_id=10, initial_cfg={}, voice_service=SimpleNamespace(), chat_service=SimpleNamespace()  # type: ignore[arg-type]
        )
        s2 = await manager.create_session(
            user_id=10, initial_cfg={}, voice_service=SimpleNamespace(), chat_service=SimpleNamespace()  # type: ignore[arg-type]
        )
        assert len(manager._tasks) == 2

        # 第 3 个房间应自动清理最旧房间 s1
        s3 = await manager.create_session(
            user_id=10, initial_cfg={}, voice_service=SimpleNamespace(), chat_service=SimpleNamespace()  # type: ignore[arg-type]
        )
        assert s1["room"] not in manager._tasks
        assert s2["room"] in manager._tasks
        assert s3["room"] in manager._tasks
        assert created_rooms[0].disconnected is True

        # 会话吊销应立即断开对应房间
        revoke_event = asyncio.Event()

        class _FakeRevocations:
            @contextmanager
            def subscribe(self, sid):
                yield revoke_event

        sid = uuid4()
        s4 = await manager.create_session(
            user_id=20,
            initial_cfg={},
            voice_service=SimpleNamespace(),  # type: ignore[arg-type]
            chat_service=SimpleNamespace(),  # type: ignore[arg-type]
            session_id=sid,
            revocations=_FakeRevocations(),
        )
        assert s4["room"] in manager._tasks
        room_4 = created_rooms[-1]
        revoke_event.set()
        await asyncio.sleep(0.05)
        assert room_4.disconnected is True
        assert any(p.get("code") == "SESSION_REVOKED" for p in room_4.local_participant.published)
    finally:
        await manager.close_all()


@pytest.mark.asyncio
async def test_voice_pipeline_offloads_pcm_decoder_to_thread(monkeypatch: pytest.MonkeyPatch) -> None:
    to_thread_calls: list[str] = []
    real_to_thread = asyncio.to_thread

    async def spy_to_thread(fn, *args, **kwargs):
        to_thread_calls.append(getattr(fn, "__name__", str(fn)))
        return await real_to_thread(fn, *args, **kwargs)

    monkeypatch.setattr(voice_pipeline.asyncio, "to_thread", spy_to_thread)

    class _FakeDecoder:
        @staticmethod
        def supports_media_type(mt: str) -> bool:
            return mt == "audio/mpeg"

        def __init__(self, mt: str) -> None:
            pass

        def feed(self, part: bytes) -> list[bytes]:
            return [b"\x01\x02"]

        def flush(self) -> list[bytes]:
            return [b"\x03\x04"]

    monkeypatch.setattr(voice_pipeline, "StreamingPcmDecoder", _FakeDecoder)

    class _FakeVoiceService:
        async def preview(self, user_id, payload):
            async def _gen():
                yield b"mp3-part-1"

            return _gen(), "audio/mpeg"

    class _FakeChatService:
        @asynccontextmanager
        async def prepare_run(self, user_id, req):
            yield SimpleNamespace()

        async def stream_run(self, ctx):
            yield SimpleNamespace(event="token", data={"content": "你好世界。"})
            yield SimpleNamespace(event="done", data={"status": "completed"})

    frames: list[bytes] = []

    class _Adapter:
        async def on_transcript(self, text: str) -> None:
            pass

        async def on_chat_event(self, event: str, data: dict) -> None:
            pass

        async def on_audio_frame(self, seq: int, media_type: str, audio: bytes) -> None:
            frames.append(audio)

        async def on_audio_error(self, seq: int, message: str) -> None:
            pass

        async def on_audio_abort(self) -> None:
            pass

        async def on_compliance_violation(self, data: dict) -> None:
            pass

        async def on_error(self, code: str, message: str) -> None:
            pass

        async def on_done(self, status: str, payload=None) -> None:
            pass

    pipe = voice_pipeline.VoiceTurnPipeline(
        voice_service=_FakeVoiceService(),  # type: ignore[arg-type]
        chat_service=_FakeChatService(),  # type: ignore[arg-type]
    )
    turn = voice_pipeline.VoiceTurnInput(
        user_id=1,
        thread_id=uuid4(),
        asr_model_id="local:sensevoice-small",
        voice_id=None,
        system_model_id="local:edge-tts:zh-CN-XiaoxiaoNeural",
        speed=1.0,
        text="你好",
        stream_pcm=True,
    )
    await pipe.execute(turn, _Adapter())
    assert frames == [b"\x01\x02", b"\x03\x04"]
    assert "feed" in to_thread_calls
    assert "flush" in to_thread_calls


@pytest.mark.asyncio
async def test_checkpointer_pool_size_configurable_and_orphan_sql_uses_uuid_pk(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    assert settings.db.checkpoint_pool_max_size == 10

    captured_sql: list[str] = []

    @asynccontextmanager
    async def fake_open_session():
        class _S:
            async def scalars(self, stmt, params=None):
                captured_sql.append(str(stmt))
                return iter([])

        yield _S()

    monkeypatch.setattr(checkpointer_infra, "open_session", fake_open_session)
    assert await checkpointer_infra.cleanup_orphan_checkpoints() == 0
    assert "t.id::text" not in captured_sql[0]
    assert "all_threads.thread_id::uuid" in captured_sql[0]


def test_milvus_delete_client_reused_and_closed(monkeypatch: pytest.MonkeyPatch) -> None:
    created: list[MagicMock] = []

    def fake_client(*, uri: str):
        m = MagicMock()
        m.uri = uri
        m.has_collection.return_value = True
        created.append(m)
        return m

    monkeypatch.setattr(milvus_infra, "MilvusClient", fake_client)
    milvus_infra.close_milvus_store()

    milvus_infra._delete_collection_vectors_sync("col_a", 'doc_id == "1"')
    milvus_infra._delete_collection_vectors_sync("col_b", 'doc_id == "2"')
    assert len(created) == 1
    assert created[0].delete.call_count == 2
    assert created[0].close.call_count == 0

    milvus_infra.close_milvus_store()
    assert created[0].close.call_count == 1


@pytest.mark.asyncio
async def test_analytics_moves_zremrangebyscore_from_write_to_read_path(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    write_ops: list[str] = []
    read_ops: list[str] = []

    class _Pipe:
        def pfadd(self, *a, **kw):
            write_ops.append("pfadd")
            return self

        def expire(self, *a, **kw):
            write_ops.append("expire")
            return self

        def zadd(self, *a, **kw):
            write_ops.append("zadd")
            return self

        def zremrangebyscore(self, *a, **kw):
            write_ops.append("zremrangebyscore")
            return self

        def hincrby(self, *a, **kw):
            write_ops.append("hincrby")
            return self

        async def execute(self):
            return []

    class _Redis:
        def pipeline(self, transaction: bool = False):
            return _Pipe()

        async def zremrangebyscore(self, *a, **kw):
            read_ops.append("zremrangebyscore")
            return 0

        async def zcount(self, *a, **kw):
            read_ops.append("zcount")
            return 1

        async def pfcount(self, *a, **kw):
            return 1

        async def hgetall(self, *a, **kw):
            return {}

    monkeypatch.setattr(analytics_infra, "get_redis", lambda: _Redis())

    await analytics_infra.record_user_activity(1)
    assert "zadd" in write_ops
    assert "zremrangebyscore" not in write_ops

    snap = await analytics_infra.read_realtime_snapshot()
    assert snap.redis_connected is True
    assert read_ops == ["zremrangebyscore", "zcount"]
