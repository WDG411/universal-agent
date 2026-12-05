# 模型目录应用服务：协调平台连接、模型 CRUD、百炼同步/配额与语音职责配置。运行时目录同步位于 catalog_sync.py。

import asyncio
from collections.abc import Collection, Iterable
from dataclasses import dataclass, field
from urllib.parse import urlsplit
from uuid import UUID, uuid4

from sqlalchemy.exc import IntegrityError
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.config import load_merged_env
from app.core.exceptions import ApplicationError, ConflictError, ForbiddenError
from app.core.logging import get_logger
from app.infra.llm import ModelFactory, ModelNotFoundError, model_registry
from app.infra.llm.providers import PROVIDERS
from app.infra.llm.roles import ROLE_SPECS, CatalogRole, list_model_role_options
from app.infra.redis import (
    BAILIAN_QUOTAS_CACHE_TTL_SECONDS,
    bailian_quotas_key,
    cache_delete,
    cache_get_json,
    cache_set_json,
)
from app.infra.speech import SUPPORTED_ASR_MODELS, SUPPORTED_TTS_MODELS
from app.modules.auth.models import User
from app.modules.voice.references import clear_local_voice_profiles, voice_profile_models

from .bailian_catalog import BAILIAN_MODEL_PRESETS, SPEECH_PRESETS
from .bailian_client import BailianCatalogClient, discover_bailian_presets
from .catalog_sync import (
    build_connection_spec as _connection_spec,
    build_registry as _build_registry,
    default_base_url as _default_base_url,
    get_user_catalog,
    is_platform_available as _available,
    listen_for_model_changes,
    refresh_model_catalog,
)
from .credentials import decrypt_key, encrypt_key
from .models import CatalogRevision, ModelEntry, ModelPlatform, RoleBinding
from .repository import ModelCatalogRepository
from .schemas import (
    BailianModelQuotaView,
    BailianPlatformQuotasResponse,
    BailianPriceView,
    CatalogModelKind,
    CatalogReferences,
    ClearLocalVoiceProfilesResponse,
    ConsoleResponse,
    ImportBailianResponse,
    IngestionReference,
    ModelCreate,
    ModelKey,
    ModelMetaResponse,
    ModelSaveResponse,
    ModelUpdate,
    ModelView,
    PlatformCreate,
    PlatformDelete,
    PlatformKey,
    PlatformQuotaQuery,
    PlatformUpdate,
    PlatformView,
    ProviderView,
    RoleUpdate,
    RoleView,
    SpeechModelKind,
)

__all__ = [
    "ModelCatalogService",
    "SpeechModelConnection",
    "SpeechModelOption",
    "get_user_catalog",
    "listen_for_model_changes",
    "refresh_model_catalog",
]

logger = get_logger(__name__)
_SPEECH_UPSTREAMS: dict[str, frozenset[str]] = {
    "asr": SUPPORTED_ASR_MODELS,
    "tts": SUPPORTED_TTS_MODELS,
}


@dataclass(frozen=True, slots=True)
class SpeechModelOption:
    id: str
    display_name: str
    upstream_name: str


@dataclass(frozen=True, slots=True)
class SpeechModelConnection(SpeechModelOption):
    platform_id: UUID
    base_url: str
    api_key: str = field(repr=False)


def _new_entry(user_id: int, payload: ModelCreate) -> ModelEntry:
    return ModelEntry(id=str(uuid4()), user_id=user_id, **payload.model_dump())


def _check_public_endpoint(provider: str, url: str) -> None:
    """Custom gateways can access internal services. Ordinary users use provider-owned endpoints."""
    spec = PROVIDERS[provider].spec
    if url == spec.default_base_url:
        return
    parts = urlsplit(url)
    host = parts.hostname or ""
    official_workspace = provider == "dashscope" and parts.scheme == "https" and parts.port in (None, 443) and (
        host == "dashscope-intl.aliyuncs.com" or host.endswith((".cn-beijing.maas.aliyuncs.com", ".ap-southeast-1.maas.aliyuncs.com"))
    )
    if not official_workspace:
        raise ForbiddenError("此平台地址需要管理员配置，可使用提供商默认地址")


def _provider_kinds(provider: str) -> tuple[CatalogModelKind, ...]:
    kinds = PROVIDERS[provider].kinds
    if provider == "dashscope":
        return (*kinds, "asr", "tts")
    return kinds


class ModelCatalogService:
    """协调模型目录权限、持久写入与运行时刷新。"""

    def __init__(self, session: AsyncSession) -> None:
        self.session = session
        self.repo = ModelCatalogRepository(session)

    async def lock_for_speech(self, user_id: int) -> None:
        """Hold a shared catalog lock until the caller's short transaction closes."""
        await self.repo.revision(user_id)

    async def list_speech_models(self, user_id: int, kind: SpeechModelKind) -> list[SpeechModelOption]:
        """List enabled, configured speech models without exposing credentials."""
        return [
            SpeechModelOption(model.id, model.display_name, model.upstream_name)
            for model, platform in await self.repo.speech_models(user_id, kind, _SPEECH_UPSTREAMS[kind])
            if _available(platform)
        ]

    async def resolve_speech_model(
        self,
        user_id: int,
        model_id: str,
        kind: SpeechModelKind,
        *,
        require_enabled: bool = True,
        lock_catalog: bool = False,
    ) -> SpeechModelConnection:
        """Resolve current provider credentials for an authorized speech use case."""
        if lock_catalog:
            await self.lock_for_speech(user_id)
        rows = await self.repo.speech_models(
            user_id, kind, _SPEECH_UPSTREAMS[kind], model_id=model_id, require_enabled=require_enabled,
        )
        if not rows:
            raise ApplicationError("请选择可用且类型匹配的语音模型", status_code=422, code="INVALID_SPEECH_MODEL")
        model, platform = rows[0]
        env = load_merged_env()
        if not _available(platform):
            raise ApplicationError("语音模型平台缺少可用的凭证", status_code=503, code="SPEECH_MODEL_UNAVAILABLE")
        api_key, base_url = ModelFactory.resolve_auth(_connection_spec(platform), env)
        return SpeechModelConnection(model.id, model.display_name, model.upstream_name, platform.id, base_url, api_key)

    async def get_metadata(self, user_id: int) -> ModelMetaResponse:
        catalog = await get_user_catalog(user_id)
        return ModelMetaResponse(
            loaded_models=catalog.list_models(),
            roles=catalog.list_roles(),
            role_options=list_model_role_options(catalog),
            model_labels={entry.id: entry.display_name for entry in await self.repo.models(user_id)},
        )

    async def get_console(self, user: User) -> ConsoleResponse:
        await self.repo.revision(user.id)
        env = load_merged_env()
        platforms = await self.repo.platforms(user.id)
        bindings = {row.role: row.model_id for row in await self.repo.roles(user.id)}
        return ConsoleResponse(
            can_manage=True,
            models=[
                ModelView(
                    id=model.id,
                    display_name=model.display_name,
                    upstream_name=model.upstream_name,
                    platform_id=model.platform_id,
                    kind=model.kind,
                    enabled=model.enabled,
                    temperature=model.temperature,
                    max_tokens=model.max_tokens,
                    disable_thinking=model.disable_thinking,
                    dimensions=model.dimensions,
                )
                for model in await self.repo.models(user.id)
            ],
            platforms=[
                PlatformView(
                    id=platform.id,
                    name=platform.name,
                    provider=platform.provider,
                    base_url=platform.base_url,
                    has_api_key=bool(platform.api_key_ciphertext),
                    api_key=decrypt_key(platform.api_key_ciphertext) if platform.api_key_ciphertext else None,
                )
                for platform in platforms
            ],
            providers=[
                ProviderView(
                    name=name,
                    label=adapter.label,
                    kinds=_provider_kinds(name),
                    requires_api_key=bool(adapter.spec.api_key_env),
                    default_base_url=_default_base_url(name, env),
                )
                for name, adapter in PROVIDERS.items()
            ],
            roles=[
                RoleView(role=role, label=spec.label, kind=spec.kind, group=spec.group, model_id=bindings.get(role, ""))
                for role, spec in ROLE_SPECS.items()
            ],
        )

    async def _start_edit(self, user: User) -> CatalogRevision:
        return await self.repo.revision(user.id, writable=True)

    async def _finish_edit(self, revision: CatalogRevision) -> None:
        try:
            await self.session.flush()
            owner = revision.user_id
            replacement = _build_registry(
                await self.repo.models(owner),
                await self.repo.roles(owner),
                await self.repo.platforms(owner),
            )
            version = await self.repo.notify_change(revision)
            await self.session.commit()
        except IntegrityError as exc:
            await self.session.rollback()
            constraint = getattr(getattr(exc.orig, "__cause__", None), "constraint_name", None)
            if constraint == "models_owner_platform_upstream_key":
                raise ConflictError("该平台已有同名上游模型", code="MODEL_ALREADY_EXISTS") from exc
            raise ConflictError("模型仍被引用，无法完成修改", code="MODEL_IN_USE") from exc
        model_registry.install(owner, version, replacement)

    async def _get(self, user_id: int, model_id: str) -> ModelEntry:
        model = await self.session.get(ModelEntry, model_id)
        if model is None or model.user_id != user_id:
            raise ModelNotFoundError("模型目录中找不到该条目")
        return model

    async def _get_platform(self, user_id: int, platform_id: UUID) -> ModelPlatform:
        platform = await self.session.get(ModelPlatform, platform_id)
        if platform is None or platform.user_id != user_id:
            raise ApplicationError("指定平台不存在", status_code=404, code="MODEL_PLATFORM_NOT_FOUND")
        return platform

    @staticmethod
    def _check_kind(provider: str, kind: str) -> None:
        if kind not in _provider_kinds(provider):
            raise ApplicationError("所选平台的提供商不支持此模型类型", status_code=422, code="INVALID_MODEL_PROVIDER")

    @staticmethod
    def _check_speech_upstream(kind: str, upstream_name: str) -> None:
        supported = _SPEECH_UPSTREAMS.get(kind)
        if supported is not None and upstream_name not in supported:
            raise ApplicationError(
                f"语音模型可选上游名称：{'、'.join(sorted(supported))}",
                status_code=422,
                code="UNSUPPORTED_SPEECH_UPSTREAM",
            )

    async def _check_voice_references(self, user_id: int, model_ids: Iterable[str]) -> None:
        referenced = await voice_profile_models(self.session, user_id, model_ids)
        if referenced:
            raise ConflictError(
                "模型仍被复刻音色引用，请先处理本地音色记录",
                code="MODEL_IN_USE",
                detail={"dependency": "voice_profiles", "model_ids": referenced},
            )

    @staticmethod
    def _apply_platform(user: User, platform: ModelPlatform, payload: PlatformCreate) -> None:
        target_url = str(payload.base_url).rstrip("/") if payload.base_url is not None else None
        if platform.api_key_ciphertext and "api_key" not in payload.model_fields_set and (
            platform.provider != payload.provider or platform.base_url != target_url
        ):
            raise ApplicationError(
                "更换提供商或 Base URL 时，请重新填写或清除平台 API Key",
                status_code=422,
                code="MODEL_KEY_REENTRY_REQUIRED",
            )
        platform.name = payload.name
        platform.provider = payload.provider
        platform.base_url = target_url
        if "api_key" in payload.model_fields_set:
            value = payload.api_key.get_secret_value().strip() if payload.api_key is not None else ""
            platform.api_key_ciphertext = encrypt_key(value) if value else None
        if not _available(platform):
            raise ApplicationError("请填写此平台的 API Key", status_code=422, code="MODEL_API_KEY_REQUIRED")

    async def _reindex(self, models: list[ModelEntry]) -> int:
        if not models:
            return 0
        count = 0
        for model in models:
            model.catalog_id = uuid4()
            await self.session.flush()
            count += await self.repo.queue_reindex(model.id, model.catalog_id)
        return count

    async def _check_unused(self, model_ids: Collection[str], user_id: int) -> None:
        roles = await self.repo.referenced_roles(model_ids, user_id)
        bases = await self.repo.referenced_knowledge_bases(model_ids, user_id)
        jobs = await self.repo.referenced_ingestion_jobs(model_ids, user_id)
        if not (roles or bases or jobs):
            return
        visible_jobs = [
            IngestionReference(file_name=file_name, knowledge_base=base_name, status=status)
            for file_name, base_name, status in jobs
        ]
        detail = CatalogReferences(
            roles=[ROLE_SPECS[role].label if role in ROLE_SPECS else role for role in roles],
            knowledge_bases=bases,
            ingestion_jobs=visible_jobs,
        )
        raise ConflictError("存在模型引用，请先处理以下条目", code="MODEL_IN_USE", detail=detail.model_dump())

    async def create_platform(self, user: User, payload: PlatformCreate) -> None:
        revision = await self._start_edit(user)
        platform = ModelPlatform(user_id=user.id)
        self._apply_platform(user, platform, payload)
        self.session.add(platform)
        await self._finish_edit(revision)

    async def update_platform(self, user: User, payload: PlatformUpdate) -> ModelSaveResponse:
        revision = await self._start_edit(user)
        platform = await self._get_platform(user.id, payload.id)
        attached = await self.repo.platform_models(platform.id, user.id)
        for entry in attached:
            self._check_kind(payload.provider, entry.kind)

        previous_connection = platform.provider, platform.base_url
        self._apply_platform(user, platform, payload)
        reindex_count = 0
        if (platform.provider, platform.base_url) != previous_connection:
            await self._check_voice_references(user.id, (entry.id for entry in attached if entry.kind == "tts"))
            reindex_count = await self._reindex([entry for entry in attached if entry.kind == "embedding"])

        await self._finish_edit(revision)
        await cache_delete(bailian_quotas_key(platform.id))
        return ModelSaveResponse(reindex_documents=reindex_count)

    async def delete_platform(self, user: User, payload: PlatformDelete) -> None:
        revision = await self._start_edit(user)
        platform = await self._get_platform(user.id, payload.id)
        platform_id = platform.id
        attached = await self.repo.platform_models(platform_id, user.id)
        model_ids = {model.id for model in attached}
        if model_ids != set(payload.model_ids):
            raise ConflictError("关联模型列表已变化，请核对后重新确认", code="MODEL_PLATFORM_MODELS_CHANGED")
        if model_ids:
            await self._check_unused(model_ids, user.id)
            await self._check_voice_references(user.id, (model.id for model in attached if model.kind == "tts"))
            try:
                await self.repo.delete_platform_models(platform_id, user.id, model_ids)
            except IntegrityError as exc:
                await self.session.rollback()
                raise ConflictError("模型仍被引用，无法完成删除", code="MODEL_IN_USE") from exc
        await self.session.delete(platform)
        await self._finish_edit(revision)
        await cache_delete(bailian_quotas_key(platform_id))

    async def create(self, user: User, payload: ModelCreate) -> None:
        revision = await self._start_edit(user)
        platform = await self._get_platform(user.id, payload.platform_id)
        self._check_kind(platform.provider, payload.kind)
        self._check_speech_upstream(payload.kind, payload.upstream_name)
        self.session.add(_new_entry(user.id, payload))
        await self._finish_edit(revision)
        await cache_delete(bailian_quotas_key(platform.id))

    async def import_bailian(
        self, user: User, payload: PlatformKey, *, speech_only: bool = False,
    ) -> ImportBailianResponse:
        revision = await self._start_edit(user)
        platform = await self._get_platform(user.id, payload.id)
        if platform.provider != "dashscope":
            raise ApplicationError("请选择 DashScope 平台", status_code=422, code="INVALID_MODEL_PROVIDER")
        existing = await self.repo.platform_model_names(platform.id)
        if platform.api_key_ciphertext:
            env = load_merged_env()
            client = BailianCatalogClient(
                base_url=platform.base_url or _default_base_url("dashscope", env),
                api_key=decrypt_key(platform.api_key_ciphertext),
            )
            remote_models, authorized_ids, compatible_ids = await asyncio.gather(
                client.fetch_models(),
                client.fetch_authorized_model_ids(),
                client.fetch_compatible_model_ids(),
            )
            candidates = discover_bailian_presets(
                remote_models,
                authorized_ids,
                compatible_chat_ids=compatible_ids,
                speech_only=speech_only,
            )
        else:
            presets = SPEECH_PRESETS if speech_only else BAILIAN_MODEL_PRESETS
            candidates = [(preset, preset.upstream_name) for preset in presets]

        entries = [
            _new_entry(user.id, ModelCreate(
                platform_id=platform.id,
                kind=preset.kind,
                upstream_name=preset.upstream_name,
                display_name=preset.upstream_name,
                dimensions=preset.dimensions,
            ))
            for preset, _display_name in candidates
            if preset.upstream_name not in existing
        ]
        if entries:
            self.session.add_all(entries)
            await self._finish_edit(revision)
            await cache_delete(bailian_quotas_key(platform.id))
        return ImportBailianResponse(added_models=len(entries))

    async def get_bailian_quotas(
        self, user: User, payload: PlatformKey | PlatformQuotaQuery,
    ) -> BailianPlatformQuotasResponse:
        platform = await self._get_platform(user.id, payload.id)
        if platform.provider != "dashscope":
            raise ApplicationError("仅 DashScope 平台支持查询限流与定价信息", status_code=422, code="INVALID_MODEL_PROVIDER")
        if not platform.api_key_ciphertext:
            raise ApplicationError("请先为该百炼平台配置 API Key", status_code=422, code="MODEL_KEY_REQUIRED")

        cache_k = bailian_quotas_key(platform.id)
        force_refresh = bool(getattr(payload, "force_refresh", False))
        if not force_refresh:
            cached = await cache_get_json(cache_k)
            if isinstance(cached, dict):
                try:
                    return BailianPlatformQuotasResponse.model_validate(cached)
                except Exception:
                    pass

        env = load_merged_env()
        client = BailianCatalogClient(
            base_url=platform.base_url or _default_base_url("dashscope", env),
            api_key=decrypt_key(platform.api_key_ciphertext),
        )
        saved_names = await self.repo.platform_model_names(platform.id)
        remote_models, limits = await asyncio.gather(client.fetch_models(), client.fetch_limits())
        by_id = {m.model: m for m in remote_models}
        target_ids = sorted(saved_names) if saved_names else sorted(by_id.keys())
        items: list[BailianModelQuotaView] = []
        for model_id in target_ids:
            remote = by_id.get(model_id)
            limit = limits.get(model_id)
            if remote is None and limit is None:
                continue
            items.append(BailianModelQuotaView(
                model=model_id,
                name=remote.name if remote else model_id,
                context_window=remote.context_window if remote else None,
                max_input_tokens=remote.max_input_tokens if remote else None,
                max_output_tokens=remote.max_output_tokens if remote else None,
                request_limit=limit.request_limit if limit else None,
                request_limit_period=limit.request_limit_period if limit else None,
                usage_limit=limit.usage_limit if limit else None,
                usage_limit_field=limit.usage_limit_field if limit else None,
                usage_limit_period=limit.usage_limit_period if limit else None,
                workspace_request_limit=limit.workspace_request_limit if limit else None,
                workspace_usage_limit=limit.workspace_usage_limit if limit else None,
                prices=[
                    BailianPriceView(
                        type=price.type,
                        price=price.price,
                        price_unit=price.price_unit,
                        price_name=price.price_name,
                        range_name=price.range_name,
                    )
                    for price in (remote.prices if remote else ())
                ],
            ))
        response = BailianPlatformQuotasResponse(platform_id=platform.id, models=items)
        await cache_set_json(
            cache_k,
            response.model_dump(mode="json"),
            ttl_seconds=BAILIAN_QUOTAS_CACHE_TTL_SECONDS,
        )
        return response

    async def update(self, user: User, payload: ModelUpdate) -> ModelSaveResponse:
        revision = await self._start_edit(user)
        model = await self._get(user.id, payload.id)
        platform = await self._get_platform(user.id, payload.platform_id)
        self._check_kind(platform.provider, payload.kind)
        self._check_speech_upstream(payload.kind, payload.upstream_name)
        if model.kind == "tts" and (model.kind, model.upstream_name, model.platform_id) != (
            payload.kind, payload.upstream_name, payload.platform_id,
        ):
            await self._check_voice_references(user.id, (model.id,))
        if payload.kind != model.kind or (not payload.enabled and model.enabled):
            await self._check_unused((model.id,), user.id)

        old_platform_id = model.platform_id
        old_space = (model.upstream_name, model.platform_id, model.dimensions)
        for field_name, value in payload.model_dump(exclude={"id"}).items():
            setattr(model, field_name, value)
        new_space = (model.upstream_name, model.platform_id, model.dimensions)
        reindex_count = await self._reindex([model]) if model.kind == "embedding" and old_space != new_space else 0

        await self._finish_edit(revision)
        await cache_delete(bailian_quotas_key(old_platform_id), bailian_quotas_key(platform.id))
        return ModelSaveResponse(reindex_documents=reindex_count)

    async def delete(self, user: User, payload: ModelKey) -> None:
        revision = await self._start_edit(user)
        model = await self._get(user.id, payload.id)
        platform_id = model.platform_id
        await self._check_unused((model.id,), user.id)
        if model.kind == "tts":
            await self._check_voice_references(user.id, (model.id,))
        await self.session.delete(model)
        await self._finish_edit(revision)
        await cache_delete(bailian_quotas_key(platform_id))

    async def clear_local_voice_profiles(self, user: User, payload: ModelKey) -> ClearLocalVoiceProfilesResponse:
        await self._start_edit(user)
        model = await self._get(user.id, payload.id)
        if model.kind != "tts":
            raise ApplicationError("只能清理语音合成模型的音色引用", status_code=422, code="INVALID_SPEECH_MODEL")
        removed = await clear_local_voice_profiles(self.session, user.id, model.id)
        await self.session.commit()
        logger.info("用户清理模型的本地音色记录", user_id=user.id, model_id=payload.id, removed=removed)
        return ClearLocalVoiceProfilesResponse(removed_voice_profiles=removed)

    async def _require_role_model(self, user_id: int, role: CatalogRole, model_id: str) -> ModelEntry:
        model = await self._get(user_id, model_id)
        platform = await self._get_platform(user_id, model.platform_id)
        if model.kind != ROLE_SPECS[role].kind or not model.enabled or not _available(platform):
            raise ApplicationError("请为该职责选择可用且类型匹配的模型", status_code=422, code="INVALID_ROLE_MODEL")
        return model

    async def set_role(self, user: User, payload: RoleUpdate) -> None:
        revision = await self._start_edit(user)
        binding = await self.session.get(RoleBinding, {"role": payload.role, "user_id": user.id})
        model = await self._require_role_model(user.id, payload.role, payload.model_id)
        if binding is None:
            self.session.add(RoleBinding(user_id=user.id, role=payload.role, kind=model.kind, model_id=model.id))
        else:
            binding.model_id = model.id
        await self._finish_edit(revision)
