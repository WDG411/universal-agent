import asyncio
from uuid import uuid4

import pytest
from redis.exceptions import ConnectionError as RedisConnectionError

from app.core.exceptions import ApplicationError
from app.modules.runs import concurrency
from app.modules.runs.concurrency import InMemoryRunGateBackend, RedisRunGateBackend, RunGate
from app.modules.runs.exceptions import ThreadBusyError


@pytest.mark.asyncio
async def test_in_memory_run_gate_blocks_concurrent_thread_and_releases():
    gate = RunGate(InMemoryRunGateBackend(), ttl_seconds=1.0, renew_interval_seconds=0.2)
    tid = uuid4()

    async with gate.reserve(tid):
        with pytest.raises(ThreadBusyError):
            async with gate.reserve(tid):
                pass

    # Released cleanly and can be re-acquired.
    async with gate.reserve(tid):
        pass


@pytest.mark.asyncio
async def test_run_gate_renews_ttl_periodically_and_releases_on_cancellation():
    renewals: list[tuple[str, float]] = []
    released: list[str] = []

    class TrackingBackend:
        async def acquire(self, thread_id, token, ttl_seconds):
            return True

        async def renew(self, thread_id, token, ttl_seconds):
            renewals.append((token, ttl_seconds))
            return True

        async def release(self, thread_id, token):
            released.append(token)

    gate = RunGate(TrackingBackend(), ttl_seconds=0.5, renew_interval_seconds=0.05)
    tid = uuid4()

    async def worker():
        async with gate.reserve(tid):
            await asyncio.sleep(0.16)
            raise asyncio.CancelledError

    task = asyncio.create_task(worker())
    with pytest.raises(asyncio.CancelledError):
        await task

    assert len(renewals) >= 2
    assert len(released) == 1
    assert renewals[0][0] == released[0]


@pytest.mark.asyncio
async def test_redis_run_gate_backend_uses_atomic_set_nx_px_and_lua_scripts(monkeypatch):
    store: dict[str, str] = {}
    eval_calls: list[tuple[str, tuple]] = []

    class FakeRedis:
        async def set(self, key, value, *, nx=False, px=None):
            assert nx is True and px == 30_000
            if key in store:
                return None
            store[key] = value
            return True

        async def eval(self, script, numkeys, *args):
            eval_calls.append((script, args))
            key, token = args[0], args[1]
            if "PEXPIRE" in script:
                return 1 if store.get(key) == token else 0
            if "DEL" in script:
                if store.get(key) == token:
                    del store[key]
                    return 1
                return 0
            return 0

    monkeypatch.setattr(concurrency, "get_redis", lambda: FakeRedis())
    backend = RedisRunGateBackend()
    tid = uuid4()

    assert await backend.acquire(tid, "tok-1", 30.0) is True
    assert await backend.acquire(tid, "tok-2", 30.0) is False
    # Wrong token cannot renew or release another owner's lock.
    assert await backend.renew(tid, "tok-2", 30.0) is False
    await backend.release(tid, "tok-2")
    assert await backend.renew(tid, "tok-1", 30.0) is True
    await backend.release(tid, "tok-1")
    assert await backend.acquire(tid, "tok-2", 30.0) is True


@pytest.mark.asyncio
async def test_redis_run_gate_backend_fails_closed_on_redis_outage(monkeypatch):
    class BrokenRedis:
        async def set(self, *args, **kwargs):
            raise RedisConnectionError("redis down")

    monkeypatch.setattr(concurrency, "get_redis", lambda: BrokenRedis())
    gate = RunGate(RedisRunGateBackend())
    with pytest.raises(ApplicationError) as exc:
        async with gate.reserve(uuid4()):
            pass
    assert exc.value.status_code == 503
    assert exc.value.code == "RUN_GATE_UNAVAILABLE"
