from unittest.mock import AsyncMock

import pytest

from app.infra.llm import ModelRuntime
from app.modules.models import catalog_sync
from app.modules.models import service as models_service


class FakeRegistry:
    def __init__(self, tag: str) -> None:
        self.tag = tag
        self.aclose = AsyncMock()


@pytest.mark.asyncio
async def test_model_runtime_lru_evicts_least_recently_used_and_closes_on_drain():
    runtime = ModelRuntime(max_users=2, retire_grace_seconds=0.0)
    r1, r2, r3 = FakeRegistry("u1"), FakeRegistry("u2"), FakeRegistry("u3")

    runtime.install(1, 1, r1)  # type: ignore[arg-type]
    runtime.install(2, 1, r2)  # type: ignore[arg-type]
    # Touch user 1 so user 2 becomes LRU.
    assert runtime.for_user(1) is r1
    runtime.install(3, 1, r3)  # type: ignore[arg-type]

    assert runtime.cached_user_ids() == (1, 3)
    assert runtime.is_cached(2) is False
    assert runtime.version(2) == -1

    drained = await runtime.drain_retired()
    assert drained == 1
    r2.aclose.assert_awaited_once()
    r1.aclose.assert_not_awaited()
    r3.aclose.assert_not_awaited()

    await runtime.aclose()
    r1.aclose.assert_awaited_once()
    r3.aclose.assert_awaited_once()
    assert runtime.cached_user_ids() == ()


@pytest.mark.asyncio
async def test_model_runtime_respects_grace_window_before_closing_retired():
    runtime = ModelRuntime(max_users=2, retire_grace_seconds=60.0)
    old_reg, new_reg = FakeRegistry("v1"), FakeRegistry("v2")

    runtime.install(1, 1, old_reg)  # type: ignore[arg-type]
    runtime.install(1, 2, new_reg)  # type: ignore[arg-type]

    # Within grace window, old registry stays open for in-flight streams.
    assert await runtime.drain_retired() == 0
    old_reg.aclose.assert_not_awaited()

    # Force drain closes immediately.
    assert await runtime.drain_retired(force=True) == 1
    old_reg.aclose.assert_awaited_once()


@pytest.mark.asyncio
async def test_refresh_model_catalog_without_user_id_only_refreshes_cached_users(monkeypatch):
    runtime = ModelRuntime(max_users=4, retire_grace_seconds=0.0)
    monkeypatch.setattr(catalog_sync, "model_registry", runtime)

    db_called = False

    def fail_if_db_opened():
        nonlocal db_called
        db_called = True
        raise AssertionError("Empty cache should not query PostgreSQL")

    monkeypatch.setattr(catalog_sync, "open_session", fail_if_db_opened)
    await models_service.refresh_model_catalog()
    assert db_called is False
