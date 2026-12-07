# 百炼平台模型发现、全量免费额度模型导入与实时限流定价查询子域服务。

from __future__ import annotations

import asyncio
from collections.abc import Awaitable, Callable
from uuid import UUID, uuid4

from sqlalchemy.ext.asyncio import AsyncSession

from app.core.config import load_merged_env
from app.core.exceptions import ApplicationError
from app.infra.redis import (
    BAILIAN_QUOTAS_CACHE_TTL_SECONDS,
    bailian_quotas_key,
    cache_delete,
    cache_get_json,
    cache_set_json,
)
from app.modules.auth.models import User

from .bailian_catalog import BAILIAN_FREE_QUOTA_BY_NAME, BAILIAN_MODEL_PRESETS, SPEECH_PRESETS, BailianModelPreset
from .bailian_client import BailianCatalogClient, discover_bailian_presets
from .catalog_sync import default_base_url
from .credentials import decrypt_key
from .models import CatalogRevision, ModelEntry, ModelPlatform
from .repository import ModelCatalogRepository
from .schemas import (
    BailianModelQuotaView,
    BailianPlatformQuotasResponse,
    BailianPriceView,
    ImportBailianResponse,
    ModelCreate,
    PlatformKey,
    PlatformQuotaQuery,
)

StartEditFn = Callable[[User], Awaitable[CatalogRevision]]
FinishEditFn = Callable[[CatalogRevision], Awaitable[None]]
GetPlatformFn = Callable[[int, UUID], Awaitable[ModelPlatform]]


def _build_quota_view(model_id: str, remote: object | None, limit: object | None) -> BailianModelQuotaView:
    prices = [
        BailianPriceView(
            type=price.type,
            price=price.price,
            price_unit=price.price_unit,
            price_name=price.price_name,
            range_name=price.range_name,
        )
        for price in (getattr(remote, "prices", ()) if remote else ())
    ]
    return BailianModelQuotaView(
        model=model_id,
        name=getattr(remote, "name", model_id) if remote else model_id,
        context_window=getattr(remote, "context_window", None) if remote else None,
        max_input_tokens=getattr(remote, "max_input_tokens", None) if remote else None,
        max_output_tokens=getattr(remote, "max_output_tokens", None) if remote else None,
        request_limit=getattr(limit, "request_limit", None) if limit else None,
        request_limit_period=getattr(limit, "request_limit_period", None) if limit else None,
        usage_limit=getattr(limit, "usage_limit", None) if limit else None,
        usage_limit_field=getattr(limit, "usage_limit_field", None) if limit else None,
        usage_limit_period=getattr(limit, "usage_limit_period", None) if limit else None,
        workspace_request_limit=getattr(limit, "workspace_request_limit", None) if limit else None,
        workspace_usage_limit=getattr(limit, "workspace_usage_limit", None) if limit else None,
        prices=prices,
    )


class BailianIntegrationService:
    """负责 DashScope 百炼平台的兼容模型发现、全量免费额度模型导入与限流定价查询（含 Redis 短时缓存）。"""

    def __init__(
        self,
        session: AsyncSession,
        repo: ModelCatalogRepository,
        *,
        get_platform: GetPlatformFn,
        start_edit: StartEditFn,
        finish_edit: FinishEditFn,
    ) -> None:
        self.session = session
        self.repo = repo
        self._get_platform = get_platform
        self._start_edit = start_edit
        self._finish_edit = finish_edit

    @staticmethod
    def _build_client(platform: ModelPlatform) -> BailianCatalogClient:
        env = load_merged_env()
        return BailianCatalogClient(
            base_url=platform.base_url or default_base_url("dashscope", env),
            api_key=decrypt_key(platform.api_key_ciphertext),
        )

    async def import_models(
        self, user: User, payload: PlatformKey, *, speech_only: bool = False,
    ) -> ImportBailianResponse:
        revision = await self._start_edit(user)
        platform = await self._get_platform(user.id, payload.id)
        if platform.provider != "dashscope":
            raise ApplicationError("请选择 DashScope 平台", status_code=422, code="INVALID_MODEL_PROVIDER")

        existing = await self.repo.platform_model_names(platform.id)

        # 以全量 132 个百炼免费额度模型为基线（导入时均按完整初始免费额度初始化）；
        # 若平台已配置 API Key，额外合并百炼接口动态发现的新增模型，保证既全量又不遗漏新上线模型。
        base_presets = SPEECH_PRESETS if speech_only else BAILIAN_MODEL_PRESETS
        merged: dict[str, BailianModelPreset] = {preset.upstream_name: preset for preset in base_presets}

        if platform.api_key_ciphertext:
            try:
                client = self._build_client(platform)
                remote_models, authorized_ids, compatible_ids = await asyncio.gather(
                    client.fetch_models(),
                    client.fetch_authorized_model_ids(),
                    client.fetch_compatible_model_ids(),
                )
                for preset, _display_name in discover_bailian_presets(
                    remote_models,
                    authorized_ids,
                    compatible_chat_ids=compatible_ids,
                    speech_only=speech_only,
                ):
                    merged.setdefault(preset.upstream_name, preset)
            except ApplicationError:
                # 远程目录暂时不可达时，仍可完成内置 132 个免费额度模型的全量导入。
                pass

        # 为该平台下已有但尚未写入初始总额度的模型补齐满额免费配额。
        backfilled = False
        if existing and hasattr(self.repo, "platform_models"):
            existing_rows = await self.repo.platform_models(platform.id, user_id=user.id)
            if isinstance(existing_rows, list):
                for row in existing_rows:
                    if row.quota_total is None and (known := BAILIAN_FREE_QUOTA_BY_NAME.get(row.upstream_name)):
                        row.quota_total = known.quota_total
                        row.quota_unit = known.quota_unit
                        row.quota_reset_policy = known.quota_reset_policy
                        backfilled = True

        entries = [
            ModelEntry(
                id=str(uuid4()),
                user_id=user.id,
                **ModelCreate(
                    platform_id=platform.id,
                    kind=preset.kind,
                    upstream_name=preset.upstream_name,
                    display_name=preset.upstream_name,
                    dimensions=preset.dimensions,
                ).model_dump(),
                quota_total=preset.quota_total,
                quota_used=0,
                quota_unit=preset.quota_unit,
                quota_reset_policy=preset.quota_reset_policy,
            )
            for preset in merged.values()
            if preset.upstream_name not in existing
        ]
        if entries or backfilled:
            if entries:
                self.session.add_all(entries)
            await self._finish_edit(revision)
            await cache_delete(bailian_quotas_key(platform.id))
        return ImportBailianResponse(added_models=len(entries))

    async def get_quotas(
        self, user: User, payload: PlatformKey | PlatformQuotaQuery,
    ) -> BailianPlatformQuotasResponse:
        platform = await self._get_platform(user.id, payload.id)
        if platform.provider != "dashscope":
            raise ApplicationError("仅 DashScope 平台支持查询限流与定价信息", status_code=422, code="INVALID_MODEL_PROVIDER")
        if not platform.api_key_ciphertext:
            raise ApplicationError("请先为该百炼平台配置 API Key", status_code=422, code="MODEL_KEY_REQUIRED")

        cache_k = bailian_quotas_key(platform.id)
        if not bool(getattr(payload, "force_refresh", False)):
            cached = await cache_get_json(cache_k)
            if isinstance(cached, dict):
                try:
                    return BailianPlatformQuotasResponse.model_validate(cached)
                except Exception:  # noqa: BLE001
                    pass

        client = self._build_client(platform)
        saved_names = await self.repo.platform_model_names(platform.id)
        remote_models, limits = await asyncio.gather(client.fetch_models(), client.fetch_limits())
        by_id = {m.model: m for m in remote_models}
        target_ids = sorted(saved_names) if saved_names else sorted(by_id.keys())
        items = [
            _build_quota_view(model_id, by_id.get(model_id), limits.get(model_id))
            for model_id in target_ids
            if by_id.get(model_id) is not None or limits.get(model_id) is not None
        ]
        response = BailianPlatformQuotasResponse(platform_id=platform.id, models=items)
        await cache_set_json(cache_k, response.model_dump(mode="json"), ttl_seconds=BAILIAN_QUOTAS_CACHE_TTL_SECONDS)
        return response
