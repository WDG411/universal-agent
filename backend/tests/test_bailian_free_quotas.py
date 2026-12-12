"""验证百炼全量 131 个免费额度模型目录、大小写去重导入、到期时间计算、剩余额度与 403 耗尽熔断标记。"""

from __future__ import annotations

from contextlib import asynccontextmanager
from unittest.mock import AsyncMock, Mock
from uuid import uuid4

import pytest

from app.infra import model_quota
from app.modules.auth.models import User
from app.modules.models import service
from app.modules.models.bailian_catalog import BAILIAN_FREE_QUOTA_BY_NAME, BAILIAN_MODEL_PRESETS
from app.modules.models.models import ModelEntry, ModelPlatform
from app.modules.models.schemas import ModelView, PlatformKey


def test_bailian_free_quota_catalog_contains_all_131_unique_models() -> None:
    names = [preset.upstream_name.lower() for preset in BAILIAN_MODEL_PRESETS]
    assert len(names) == 131
    assert len(set(names)) == 131
    assert "decision-model" not in BAILIAN_FREE_QUOTA_BY_NAME
    assert all(preset.quota_total is not None and preset.quota_total > 0 for preset in BAILIAN_MODEL_PRESETS)
    assert BAILIAN_FREE_QUOTA_BY_NAME["qwen4-max"].quota_validity_days == 90
    assert BAILIAN_FREE_QUOTA_BY_NAME["qwen3-asr-flash"].quota_validity_days == 180
    assert BAILIAN_FREE_QUOTA_BY_NAME["sambert-zhichu-v1"].quota_reset_policy == "monthly"
    assert BAILIAN_FREE_QUOTA_BY_NAME["sambert-zhichu-v1"].quota_validity_days is None


@pytest.mark.asyncio
async def test_bailian_full_import_deduplicates_case_insensitively_and_sets_expiry() -> None:
    platform = ModelPlatform(id=uuid4(), user_id=5, provider="dashscope")
    existing_primary = ModelEntry(
        id="existing-1",
        user_id=5,
        platform_id=platform.id,
        kind="chat",
        upstream_name="minimax-m2.5",
        display_name="minimax-m2.5",
        quota_total=None,
        quota_used=0,
    )
    existing_dup = ModelEntry(
        id="existing-2",
        user_id=5,
        platform_id=platform.id,
        kind="chat",
        upstream_name="MiniMax-M2.5",
        display_name="MiniMax-M2.5",
        quota_total=None,
        quota_used=0,
    )
    session = Mock()
    session.get = AsyncMock(return_value=platform)
    session.delete = AsyncMock()
    catalog = service.ModelCatalogService(session)
    catalog.repo.revision = AsyncMock()
    catalog.repo.platform_model_names = AsyncMock(return_value={"minimax-m2.5", "MiniMax-M2.5"})
    catalog.repo.platform_models = AsyncMock(return_value=[existing_primary, existing_dup])
    catalog._finish_edit = AsyncMock()
    catalog.bailian._finish_edit = catalog._finish_edit

    resp = await catalog.import_bailian(User(id=5), PlatformKey(id=platform.id))
    assert resp.added_models == 130
    session.delete.assert_awaited_once_with(existing_dup)
    assert existing_primary.quota_total == 1_000_000
    assert existing_primary.quota_expires_at is not None

    inserted = session.add_all.call_args.args[0]
    assert len(inserted) == 130
    monthly_rows = [row for row in inserted if row.quota_reset_policy == "monthly"]
    timed_rows = [row for row in inserted if row.quota_reset_policy == "once"]
    assert all(row.quota_expires_at is None for row in monthly_rows)
    assert all(row.quota_expires_at is not None for row in timed_rows)


@pytest.mark.asyncio
async def test_bailian_import_noop_rolls_back_to_release_revision_lock() -> None:
    from datetime import datetime, timezone

    platform = ModelPlatform(id=uuid4(), user_id=5, provider="dashscope")
    now = datetime.now(timezone.utc)
    existing_rows = [
        ModelEntry(
            id=f"existing-{idx}",
            user_id=5,
            platform_id=platform.id,
            kind=preset.kind,
            upstream_name=preset.upstream_name,
            display_name=preset.upstream_name,
            quota_total=preset.quota_total,
            quota_used=0,
            quota_unit=preset.quota_unit,
            quota_reset_policy=preset.quota_reset_policy,
            quota_expires_at=now if preset.quota_validity_days else None,
        )
        for idx, preset in enumerate(BAILIAN_MODEL_PRESETS)
    ]
    session = Mock()
    session.get = AsyncMock(return_value=platform)
    session.rollback = AsyncMock()
    catalog = service.ModelCatalogService(session)
    catalog.repo.revision = AsyncMock()
    catalog.repo.platform_model_names = AsyncMock(return_value={p.upstream_name for p in BAILIAN_MODEL_PRESETS})
    catalog.repo.platform_models = AsyncMock(return_value=existing_rows)
    catalog._finish_edit = AsyncMock()
    catalog.bailian._finish_edit = catalog._finish_edit

    resp = await catalog.import_bailian(User(id=5), PlatformKey(id=platform.id))
    assert resp.added_models == 0
    catalog._finish_edit.assert_not_awaited()
    session.rollback.assert_awaited_once()


def test_model_view_computes_remaining_quota_and_exhausted_flag() -> None:
    view = ModelView(
        id="m-1",
        display_name="qwen4-max",
        upstream_name="qwen4-max",
        platform_id=uuid4(),
        kind="chat",
        quota_total=1_000_000,
        quota_used=12_500,
        quota_unit="tokens",
        quota_reset_policy="once",
    )
    assert view.quota_remaining == 987_500

    exhausted_view = ModelView(
        id="m-2",
        display_name="qwen4-max",
        upstream_name="qwen4-max",
        platform_id=uuid4(),
        kind="chat",
        quota_total=1_000_000,
        quota_used=12_500,
        quota_exhausted=True,
    )
    assert exhausted_view.quota_remaining == 0


def test_is_free_tier_exhausted_error_detects_403_code() -> None:
    err = RuntimeError("Error code: 403 - {'code': 'AllocationQuota.FreeTierOnly', 'message': 'Free tier exhausted'}")
    assert model_quota.is_free_tier_exhausted_error(err) is True
    assert model_quota.is_free_tier_exhausted_error("403 AllocationQuota.FreeTierOnly") is True
    assert model_quota.is_free_tier_exhausted_error(RuntimeError("500 internal error")) is False


@pytest.mark.asyncio
async def test_mark_model_quota_exhausted_updates_db(monkeypatch: pytest.MonkeyPatch) -> None:
    captured: list[dict[str, object]] = []
    committed = False

    class FakeSession:
        async def execute(self, _stmt, params):
            captured.append(params)

        async def commit(self):
            nonlocal committed
            committed = True

    @asynccontextmanager
    async def fake_open_session():
        yield FakeSession()

    monkeypatch.setattr(model_quota, "open_session", fake_open_session)
    await model_quota.mark_model_quota_exhausted(user_id=9, model_ref="qwen4-max")
    assert committed is True
    assert captured == [{"user_id": 9, "model_ref": "qwen4-max"}]
