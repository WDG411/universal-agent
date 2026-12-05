"""验证基于 Redis Streams 的对话 SSE 断线续传缓冲、归属校验与增量补拉。"""

from uuid import uuid4

import pytest
from redis.exceptions import RedisError

from app.modules.runs import stream_buffer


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
