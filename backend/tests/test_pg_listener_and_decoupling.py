"""PgListenLoop / PgNotificationMux 基础设施与 ModelReferenceGuard 真正插件化解耦单元测试。"""

from __future__ import annotations

import asyncio
from unittest.mock import MagicMock
from uuid import uuid4

import pytest

import app.infra.pg_listener as pg_listener_mod
from app.infra.pg_listener import PgListenLoop, PgNotificationMux
import app.modules.knowledge  # noqa: F401 - 触发知识库插件注册
from app.modules.knowledge.model_reference_guard import register_knowledge_model_hooks
from app.modules.models.reference_guard import (
    build_registered_reference_guards,
    list_registered_reference_guards,
    register_model_reference_guard,
    register_model_reindex_hook,
    run_model_reindex_hooks,
    unregister_model_reference_guard,
    unregister_model_reindex_hook,
)


class _FakeNotify:
    def __init__(self, channel: str, payload: str) -> None:
        self.channel = channel
        self.payload = payload


class _FakePgConnection:
    def __init__(
        self,
        notices: list[_FakeNotify],
        *,
        fail_after_notices: Exception | None = None,
        block_after: bool = False,
    ) -> None:
        self.executed: list[str] = []
        self._notices = notices
        self._fail_after_notices = fail_after_notices
        self._block_after = block_after

    async def __aenter__(self) -> _FakePgConnection:
        return self

    async def __aexit__(self, exc_type, exc, tb) -> None:
        return None

    async def execute(self, sql: str) -> None:
        self.executed.append(sql)

    async def notifies(self):
        for notice in self._notices:
            yield notice
        if self._fail_after_notices is not None:
            raise self._fail_after_notices
        if self._block_after:
            await asyncio.Event().wait()


def test_pg_listen_loop_rejects_invalid_channel_name() -> None:
    with pytest.raises(ValueError, match="非法的 PostgreSQL LISTEN 通道名"):
        PgListenLoop("bad; DROP TABLE users", lambda _c, _p: None)


@pytest.mark.asyncio
async def test_pg_listen_loop_delivers_notices_backs_off_and_cancels_cleanly(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    received: list[tuple[str, str]] = []
    events: list[str] = []
    sleeps: list[float] = []

    attempt = 0

    async def fake_connect(_dsn: str, **_kwargs):
        nonlocal attempt
        attempt += 1
        if attempt == 1:
            raise RuntimeError("transient connection refused")
        if attempt == 2:
            return _FakePgConnection(
                [_FakeNotify("demo_channel", "42")],
                fail_after_notices=RuntimeError("connection dropped"),
            )
        return _FakePgConnection([_FakeNotify("demo_channel", "99")], block_after=True)

    async def fake_sleep(delay: float) -> None:
        sleeps.append(delay)

    monkeypatch.setattr(pg_listener_mod.asyncio, "sleep", fake_sleep)

    delivered_second = asyncio.Event()

    async def on_notify(channel: str, payload: str) -> None:
        received.append((channel, payload))
        if payload == "99":
            delivered_second.set()

    loop = PgListenLoop(
        "demo_channel",
        on_notify,
        on_connect=lambda: events.append("connect"),
        on_disconnect=lambda: events.append("disconnect"),
        dsn="postgresql://fake",
        initial_backoff=0.5,
        max_backoff=4.0,
        backoff_factor=2.0,
        connect_fn=fake_connect,
    )
    task = asyncio.create_task(loop.run_forever())
    await asyncio.wait_for(delivered_second.wait(), timeout=2.0)
    task.cancel()
    with pytest.raises(asyncio.CancelledError):
        await task

    assert received == [("demo_channel", "42"), ("demo_channel", "99")]
    # 第 1 次建连失败退避 0.5s；第 2 次建连成功重置退避后断连再退避 0.5s
    assert sleeps == [0.5, 0.5]
    assert events.count("connect") == 2
    assert events.count("disconnect") >= 2


@pytest.mark.asyncio
async def test_pg_notification_mux_routes_multiple_channels() -> None:
    hits: dict[str, list[str]] = {"ch_a": [], "ch_b": []}
    done = asyncio.Event()

    async def fake_connect(_dsn: str, **_kwargs):
        return _FakePgConnection(
            [_FakeNotify("ch_a", "1"), _FakeNotify("ch_b", "2")],
            block_after=True,
        )

    mux = PgNotificationMux(dsn="postgresql://fake", connect_fn=fake_connect)
    mux.register("ch_a", lambda _c, p: hits["ch_a"].append(p))

    def _on_b(_c: str, p: str) -> None:
        hits["ch_b"].append(p)
        done.set()

    mux.register("ch_b", _on_b)
    task = asyncio.create_task(mux.run_forever())
    await asyncio.wait_for(done.wait(), timeout=2.0)
    task.cancel()
    with pytest.raises(asyncio.CancelledError):
        await task

    assert hits == {"ch_a": ["1"], "ch_b": ["2"]}


@pytest.mark.asyncio
async def test_knowledge_guard_and_reindex_hook_registered_as_plugins() -> None:
    assert "knowledge" in list_registered_reference_guards()

    session = MagicMock()
    guards = build_registered_reference_guards(session)
    assert [g.name for g in guards] == ["knowledge"]

    # 验证自定义插件注册与卸载无需修改 models 模块代码
    custom_called: list[tuple[str, str]] = []

    class _DummyGuard:
        name = "dummy_plugin"

        async def find_references(self, user_id: int, model_ids):
            return []

        async def clear_references(self, user_id: int, model_ids):
            return None

    async def _dummy_reindex(_session, model_id: str, catalog_id, _user_id) -> int:
        custom_called.append((model_id, str(catalog_id)))
        return 3

    register_model_reference_guard("dummy_plugin", lambda _s: _DummyGuard())
    register_model_reindex_hook("dummy_plugin", _dummy_reindex)
    try:
        guard_names = [g.name for g in build_registered_reference_guards(session)]
        assert "knowledge" in guard_names
        assert "dummy_plugin" in guard_names

        cid = uuid4()
        unregister_model_reindex_hook("knowledge")
        try:
            count = await run_model_reindex_hooks(session, "emb-1", cid, user_id=7)
            assert count == 3
            assert custom_called == [("emb-1", str(cid))]
        finally:
            register_knowledge_model_hooks()
    finally:
        unregister_model_reference_guard("dummy_plugin")
        unregister_model_reindex_hook("dummy_plugin")
