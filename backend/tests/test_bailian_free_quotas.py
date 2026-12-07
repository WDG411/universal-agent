"""验证百炼全量 132 个免费额度模型目录、满额导入初始化、剩余额度计算与额度消耗记录。"""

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


def test_bailian_free_quota_catalog_contains_all_132_unique_models() -> None:
    names = [preset.upstream_name for preset in BAILIAN_MODEL_PRESETS]
    assert len(names) == 132
    assert len(set(names)) == 132
    assert all(preset.quota_total is not None and preset.quota_total > 0 for preset in BAILIAN_MODEL_PRESETS)
    assert BAILIAN_FREE_QUOTA_BY_NAME["qwen4-max"].quota_total == 1_000_000
    assert BAILIAN_FREE_QUOTA_BY_NAME["qwen-image-3.0"].kind == "vision"
    assert BAILIAN_FREE_QUOTA_BY_NAME["qwen-image-3.0"].quota_total == 10
    assert BAILIAN_FREE_QUOTA_BY_NAME["sambert-zhichu-v1"].quota_reset_policy == "monthly"
    assert BAILIAN_FREE_QUOTA_BY_NAME["text-embedding-async-v2"].quota_total == 20_000_000


@pytest.mark.asyncio
async def test_bailian_full_import_initializes_full_quota_and_backfills_existing() -> None:
    platform = ModelPlatform(id=uuid4(), user_id=5, provider="dashscope")
    existing_entry = ModelEntry(
        id="existing-1",
        user_id=5,
        platform_id=platform.id,
        kind="chat",
        upstream_name="qwen4-max",
        display_name="qwen4-max",
        quota_total=None,
        quota_used=0,
    )
    session = Mock()
    session.get = AsyncMock(return_value=platform)
    catalog = service.ModelCatalogService(session)
    catalog.repo.revision = AsyncMock()
    catalog.repo.platform_model_names = AsyncMock(return_value={"qwen4-max"})
    catalog.repo.platform_models = AsyncMock(return_value=[existing_entry])
    catalog._finish_edit = AsyncMock()
    catalog.bailian._finish_edit = catalog._finish_edit

    resp = await catalog.import_bailian(User(id=5), PlatformKey(id=platform.id))
    assert resp.added_models == 131
    # 已有模型补齐完整初始免费额度（1M，而非部分消耗后的值）
    assert existing_entry.quota_total == 1_000_000
    assert existing_entry.quota_unit == "tokens"

    inserted = session.add_all.call_args.args[0]
    assert len(inserted) == 131
    assert all(item.quota_used == 0 and item.quota_total is not None for item in inserted)


def test_model_view_computes_remaining_quota() -> None:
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


@pytest.mark.asyncio
async def test_record_model_quota_usage_executes_atomic_increment(monkeypatch: pytest.MonkeyPatch) -> None:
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
    await model_quota.record_model_quota_usage(user_id=9, model_ref="qwen4-max", amount=420)
    assert committed is True
    assert captured == [{"delta": 420, "user_id": 9, "model_ref": "qwen4-max"}]
