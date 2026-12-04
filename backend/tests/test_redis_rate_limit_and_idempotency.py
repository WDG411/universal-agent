"""验证 Redis ZSET 滑动窗口限流与 Idempotency-Key 幂等防重逻辑。"""

import json
import pytest
from pydantic import BaseModel
from redis.exceptions import RedisError

from app.core.exceptions import ApplicationError, ConflictError
from app.infra import idempotency as idempotency_mod
from app.infra import redis as redis_infra


class _SampleItem(BaseModel):
    id: int
    name: str


class _SlidingWindowFakeRedis:
    """模拟 Redis ZSET 滑动窗口脚本与 KV 操作。"""

    def __init__(self, *, fail: bool = False) -> None:
        self.zsets: dict[str, dict[str, int]] = {}
        self.kv: dict[str, str] = {}
        self.fail = fail

    def _guard(self) -> None:
        if self.fail:
            raise RedisError("simulated redis error")

    async def eval(
        self, script: str, numkeys: int, key: str, now_ms: str, window_ms: str, limit: str, member: str,
    ) -> list[int]:
        self._guard()
        now = int(now_ms)
        window = int(window_ms)
        cap = int(limit)
        bucket = self.zsets.setdefault(key, {})
        cutoff = now - window
        for k in [m for m, ts in bucket.items() if ts <= cutoff]:
            del bucket[k]
        if len(bucket) >= cap:
            return [0, len(bucket)]
        bucket[member] = now
        return [1, len(bucket)]

    async def set(self, key: str, value: str, ex: int | None = None, nx: bool = False) -> bool:
        self._guard()
        if nx and key in self.kv:
            return False
        self.kv[key] = value
        return True

    async def get(self, key: str) -> str | None:
        self._guard()
        return self.kv.get(key)

    async def delete(self, *keys: str) -> int:
        self._guard()
        removed = 0
        for key in keys:
            if key in self.kv:
                del self.kv[key]
                removed += 1
        return removed


@pytest.mark.asyncio
async def test_sliding_window_rate_limit_blocks_boundary_burst_and_recovers(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    fake = _SlidingWindowFakeRedis()
    monkeypatch.setattr(redis_infra, "get_redis", lambda: fake)

    current_time = [1000.0]
    monkeypatch.setattr(redis_infra.time, "time", lambda: current_time[0])

    # 在 t=1000s 连续放行 2 次
    await redis_infra.enforce_rate_limit("upload", "u1", limit=2, window_seconds=60)
    current_time[0] = 1059.0
    await redis_infra.enforce_rate_limit("upload", "u1", limit=2, window_seconds=60)

    # 在 t=1059.5s 第 3 次请求应被拦截（429），且被拒绝的请求不污染窗口
    current_time[0] = 1059.5
    with pytest.raises(ApplicationError) as exc_info:
        await redis_infra.enforce_rate_limit("upload", "u1", limit=2, window_seconds=60)
    assert exc_info.value.status_code == 429
    assert exc_info.value.code == "RATE_LIMITED"

    # 时间推进到 t=1061s：t=1000s 的记录滑出 60s 窗口，但 t=1059s 仍在窗口内 -> 应允许 1 次，第 2 次仍拦截
    current_time[0] = 1061.0
    await redis_infra.enforce_rate_limit("upload", "u1", limit=2, window_seconds=60)
    with pytest.raises(ApplicationError) as exc_info2:
        await redis_infra.enforce_rate_limit("upload", "u1", limit=2, window_seconds=60)
    assert exc_info2.value.status_code == 429


@pytest.mark.asyncio
async def test_sliding_window_rate_limit_returns_503_when_redis_unavailable(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    fake = _SlidingWindowFakeRedis(fail=True)
    monkeypatch.setattr(redis_infra, "get_redis", lambda: fake)

    with pytest.raises(ApplicationError) as exc_info:
        await redis_infra.enforce_rate_limit("upload", "u1", limit=5)
    assert exc_info.value.status_code == 503
    assert exc_info.value.code == "RATE_LIMIT_UNAVAILABLE"


@pytest.mark.asyncio
async def test_idempotency_replays_cached_result_and_prevents_duplicate_execution(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    fake = _SlidingWindowFakeRedis()
    monkeypatch.setattr(idempotency_mod, "get_redis", lambda: fake)

    calls = 0

    async def create_action() -> _SampleItem:
        nonlocal calls
        calls += 1
        return _SampleItem(id=calls, name="created")

    first = await idempotency_mod.run_idempotent(
        scope="thread-create",
        actor_id=1,
        key="req-abc-123",
        response_model=_SampleItem,
        action=create_action,
    )
    second = await idempotency_mod.run_idempotent(
        scope="thread-create",
        actor_id=1,
        key="req-abc-123",
        response_model=_SampleItem,
        action=create_action,
    )
    assert calls == 1
    assert first == second == _SampleItem(id=1, name="created")

    # 未携带 Idempotency-Key 时每次直接执行
    third = await idempotency_mod.run_idempotent(
        scope="thread-create",
        actor_id=1,
        key=None,
        response_model=_SampleItem,
        action=create_action,
    )
    assert calls == 2
    assert third.id == 2


@pytest.mark.asyncio
async def test_idempotency_rejects_in_progress_and_releases_on_error(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    fake = _SlidingWindowFakeRedis()
    monkeypatch.setattr(idempotency_mod, "get_redis", lambda: fake)

    # 模拟并发中存在 pending 占位 -> 返回 409
    rkey = redis_infra.idempotency_cache_key("kb-create", 1, "dup-key")
    fake.kv[rkey] = json.dumps({"state": "pending"})

    with pytest.raises(ConflictError) as exc_info:
        await idempotency_mod.run_idempotent(
            scope="kb-create",
            actor_id=1,
            key="dup-key",
            response_model=_SampleItem,
            action=lambda: _async_return(_SampleItem(id=9, name="x")),
        )
    assert exc_info.value.code == "IDEMPOTENCY_IN_PROGRESS"

    # 业务抛错时应清理 pending 占位，允许后续重试
    async def failing_action() -> _SampleItem:
        raise ValueError("boom")

    with pytest.raises(ValueError, match="boom"):
        await idempotency_mod.run_idempotent(
            scope="kb-create",
            actor_id=1,
            key="retry-key",
            response_model=_SampleItem,
            action=failing_action,
        )
    assert redis_infra.idempotency_cache_key("kb-create", 1, "retry-key") not in fake.kv


@pytest.mark.asyncio
async def test_idempotency_degrades_gracefully_on_redis_outage(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    fake = _SlidingWindowFakeRedis(fail=True)
    monkeypatch.setattr(idempotency_mod, "get_redis", lambda: fake)

    result = await idempotency_mod.run_idempotent(
        scope="kb-create",
        actor_id=1,
        key="outage-key",
        response_model=_SampleItem,
        action=lambda: _async_return(_SampleItem(id=7, name="fallback")),
    )
    assert result == _SampleItem(id=7, name="fallback")


async def _async_return(item: _SampleItem) -> _SampleItem:
    return item
