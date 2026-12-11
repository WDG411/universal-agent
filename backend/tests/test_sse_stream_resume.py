"""验证基于 Redis Streams 的对话 SSE 断线续传缓冲、阻塞连接隔离、归属校验与规范化 run_id_hex 透传。"""

from types import SimpleNamespace
from uuid import uuid4

import pytest
from redis.exceptions import RedisError

from app.infra import redis as redis_infra
from app.modules.auth import streams as auth_streams
from app.modules.auth.sessions import AccessIdentity
from app.modules.auth.streams import SessionRevocations
from app.modules.runs import router as runs_router, stream_buffer


class _FakeStreamRedis:
    """模拟 Redis Stream (XADD / XREAD / EXPIRE) 与 KV 操作。"""

    def __init__(self, *, fail: bool = False) -> None:
        self.streams: dict[str, list[tuple[str, dict[str, str]]]] = {}
        self.kv: dict[str, str] = {}
        self.fail = fail
        self._seq = 0

    def _guard(self) -> None:
        if self.fail:
            raise RedisError("simulated redis outage")

    async def set(self, key: str, value: str, ex: int | None = None) -> bool:
        self._guard()
        self.kv[key] = value
        return True

    async def get(self, key: str) -> str | None:
        self._guard()
        return self.kv.get(key)

    async def xadd(
        self, key: str, fields: dict[str, str], *, maxlen: int | None = None, approximate: bool = True,
    ) -> str:
        self._guard()
        self._seq += 1
        entry_id = f"1700000000000-{self._seq}"
        self.streams.setdefault(key, []).append((entry_id, dict(fields)))
        return entry_id

    async def expire(self, key: str, seconds: int) -> bool:
        self._guard()
        return True

    def pipeline(self, transaction: bool = False):
        redis_ref = self

        class _Pipe:
            def __init__(self) -> None:
                self._ops: list[tuple] = []

            def xadd(
                self, key: str, fields: dict[str, str], *, maxlen: int | None = None, approximate: bool = True,
            ):
                self._ops.append(("xadd", key, fields, maxlen, approximate))
                return self

            def expire(self, key: str, seconds: int):
                self._ops.append(("expire", key, seconds))
                return self

            async def execute(self) -> list[object]:
                redis_ref._guard()
                results: list[object] = []
                for op in self._ops:
                    if op[0] == "xadd":
                        results.append(await redis_ref.xadd(op[1], op[2], maxlen=op[3], approximate=op[4]))
                    elif op[0] == "expire":
                        results.append(await redis_ref.expire(op[1], op[2]))
                return results

        return _Pipe()

    async def xread(
        self, streams: dict[str, str], *, count: int = 100, block: int | None = None,
    ) -> list[tuple[str, list[tuple[str, dict[str, str]]]]]:
        self._guard()
        results: list[tuple[str, list[tuple[str, dict[str, str]]]]] = []
        for key, cursor in streams.items():
            entries = self.streams.get(key, [])
            if cursor == "0-0":
                matched = entries[:count]
            else:
                cursor_seq = int(cursor.split("-")[1])
                matched = [item for item in entries if int(item[0].split("-")[1]) > cursor_seq][:count]
            if matched:
                results.append((key, matched))
        return results


@pytest.mark.asyncio
async def test_append_and_replay_run_events_after_last_event_id(monkeypatch: pytest.MonkeyPatch) -> None:
    fake = _FakeStreamRedis()
    monkeypatch.setattr(stream_buffer, "get_redis", lambda: fake)
    monkeypatch.setattr(stream_buffer, "get_blocking_redis", lambda: fake)

    run_id_hex = uuid4().hex
    thread_id = uuid4()
    await stream_buffer.register_run_meta(run_id_hex, user_id=10, thread_id=thread_id)

    # 校验归属权
    assert await stream_buffer.verify_run_owner(run_id_hex, 10) == run_id_hex
    assert await stream_buffer.verify_run_owner(run_id_hex, 99) is None

    # 写入 4 条事件：run_start -> token("你") -> token("好") -> done
    id1 = await stream_buffer.append_run_event(run_id_hex, "run_start", '{"run_id":"x"}')
    id2 = await stream_buffer.append_run_event(run_id_hex, "token", '{"content":"你"}')
    id3 = await stream_buffer.append_run_event(run_id_hex, "token", '{"content":"好"}')
    id4 = await stream_buffer.append_run_event(run_id_hex, "done", '{"status":"completed"}')
    assert id1 and id2 and id3 and id4

    # 模拟客户端收到 id2 后断线，携带 Last-Event-ID = id2 续传 -> 应精准补拉 id3 和 id4
    replayed = [
        item
        async for item in stream_buffer.replay_run_events(
            run_id_hex, last_event_id=id2, block_ms=10, idle_timeout_seconds=1.0,
        )
    ]
    assert len(replayed) == 2
    assert replayed[0] == (id3, "token", '{"content":"好"}')
    assert replayed[1] == (id4, "done", '{"status":"completed"}')


@pytest.mark.asyncio
async def test_stream_buffer_degrades_gracefully_on_redis_outage(monkeypatch: pytest.MonkeyPatch) -> None:
    fake = _FakeStreamRedis(fail=True)
    monkeypatch.setattr(stream_buffer, "get_redis", lambda: fake)
    monkeypatch.setattr(stream_buffer, "get_blocking_redis", lambda: fake)

    run_id_hex = uuid4().hex
    await stream_buffer.register_run_meta(run_id_hex, user_id=1, thread_id=uuid4())
    entry_id = await stream_buffer.append_run_event(run_id_hex, "token", '{"content":"hi"}')
    assert entry_id is None

    replayed = [
        item
        async for item in stream_buffer.replay_run_events(
            run_id_hex, last_event_id="0-0", block_ms=10, idle_timeout_seconds=0.5,
        )
    ]
    assert replayed == []


@pytest.mark.asyncio
async def test_blocking_redis_isolated_without_socket_timeout() -> None:
    await redis_infra.close_redis()
    try:
        short_client = redis_infra.get_redis()
        blocking_client = redis_infra.get_blocking_redis()
        assert short_client is not blocking_client
        assert short_client.connection_pool.connection_kwargs["socket_timeout"] == 1
        assert blocking_client.connection_pool.connection_kwargs["socket_timeout"] is None
    finally:
        await redis_infra.close_redis()


@pytest.mark.asyncio
async def test_resume_run_events_passes_normalized_run_id_hex(monkeypatch: pytest.MonkeyPatch) -> None:
    fake = _FakeStreamRedis()
    monkeypatch.setattr(stream_buffer, "get_redis", lambda: fake)
    monkeypatch.setattr(stream_buffer, "get_blocking_redis", lambda: fake)

    async def _always_authorized(_identity: AccessIdentity) -> bool:
        return True

    monkeypatch.setattr(auth_streams, "_is_authorized", _always_authorized)

    run_uuid = uuid4()
    run_id_hex = run_uuid.hex
    await stream_buffer.register_run_meta(run_id_hex, user_id=7, thread_id=uuid4())
    await stream_buffer.append_run_event(run_id_hex, "token", '{"content":"ok"}')
    await stream_buffer.append_run_event(run_id_hex, "done", '{"status":"completed"}')

    captured_run_ids: list[str] = []
    real_replay = stream_buffer.replay_run_events

    def _spy_replay(rid: str, **kwargs):
        captured_run_ids.append(rid)
        return real_replay(rid, **kwargs)

    monkeypatch.setattr(runs_router, "replay_run_events", _spy_replay)

    fake_http = SimpleNamespace(app=SimpleNamespace(state=SimpleNamespace(session_revocations=SessionRevocations())))
    identity = AccessIdentity(user_id=7, sid=uuid4())

    # 传入带连字符的标准大写 UUID，路由应透传规范化后的 32 位小写 hex
    frames = [
        frame
        async for frame in runs_router.resume_run_events(
            run_id=str(run_uuid).upper(),
            http=fake_http,
            last_event_id_header=None,
            last_event_id_query="0-0",
            identity=identity,
        )
    ]
    assert captured_run_ids == [run_id_hex]
    assert [f.event for f in frames] == ["token", "done"]
