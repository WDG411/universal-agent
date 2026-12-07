# 模型目录应用服务门面（Facade）：协调平台连接、模型 CRUD 与角色绑定，将百炼同步与语音目录委派至专职子域服务。

from collections.abc import Collection, Iterable
from uuid import UUID, uuid4

from sqlalchemy.exc import IntegrityError
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.config import load_merged_env
from app.core.exceptions import ApplicationError, ConflictError
from app.core.logging import get_logger
from app.infra.llm import ModelNotFoundError, model_registry
from app.infra.llm.providers import PROVIDERS
from app.infra.llm.roles import ROLE_SPECS, CatalogRole, list_model_role_options
from app.infra.redis import bailian_quotas_key, cache_delete
from app.modules.auth.models import User
from app.modules.voice.references import clear_local_voice_profiles, voice_profile_models

from .bailian_service import BailianIntegrationService
from .catalog_sync import (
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
    BailianPlatformQuotasResponse,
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
from .speech_service import (
    SPEECH_UPSTREAMS,
    SpeechCatalogService,
    SpeechModelConnection,
    SpeechModelOption,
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


def _new_entry(user_id: int, payload: ModelCreate) -> ModelEntry:
    return ModelEntry(id=str(uuid4()), user_id=user_id, **payload.model_dump())


def _provider_kinds(provider: str) -> tuple[CatalogModelKind, ...]:
    kinds = PROVIDERS[provider].kinds
    if provider == "dashscope":
        return (*kinds, "asr", "tts", "vision")
    return kinds


class ModelCatalogService:
    """模型目录服务门面：对外保持稳定契约，内部组合百炼同步与语音模型子域服务。"""

    def __init__(self, session: AsyncSession) -> None:
        self.session = session
        self.repo = ModelCatalogRepository(session)
        self.bailian = BailianIntegrationService(
            session,
            self.repo,
            get_platform=self._get_platform,
            start_edit=self._start_edit,
            finish_edit=self._finish_edit,
        )
        self.speech = SpeechCatalogService(
            session,
            self.repo,
            get_model=self._get,
            start_edit=self._start_edit,
        )

    # 语音子域委派
    async def lock_for_speech(self, user_id: int) -> None:
        await self.speech.lock_for_speech(user_id)

    async def list_speech_models(self, user_id: int, kind: SpeechModelKind) -> list[SpeechModelOption]:
        return await self.speech.list_speech_models(user_id, kind)

    async def resolve_speech_model(
        self,
        user_id: int,
        model_id: str,
        kind: SpeechModelKind,
        *,
        require_enabled: bool = True,
        lock_catalog: bool = False,
    ) -> SpeechModelConnection:
        return await self.speech.resolve_speech_model(
            user_id, model_id, kind, require_enabled=require_enabled, lock_catalog=lock_catalog,
        )

    async def clear_local_voice_profiles(self, user: User, payload: ModelKey) -> ClearLocalVoiceProfilesResponse:
        return await self.speech.clear_local_voice_profiles(user, payload)

    # 百炼同步与配额子域委派
    async def import_bailian(
        self, user: User, payload: PlatformKey, *, speech_only: bool = False,
    ) -> ImportBailianResponse:
        return await self.bailian.import_models(user, payload, speech_only=speech_only)

    async def get_bailian_quotas(
        self, user: User, payload: PlatformKey | PlatformQuotaQuery,
    ) -> BailianPlatformQuotasResponse:
        return await self.bailian.get_quotas(user, payload)

    # 目录元数据与控制台视图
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
                    quota_total=model.quota_total,
                    quota_used=model.quota_used or 0,
                    quota_unit=model.quota_unit,
                    quota_reset_policy=model.quota_reset_policy,
                    quota_expires_at=model.quota_expires_at,
                    quota_exhausted=bool(model.quota_exhausted),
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

    # 事务控制与引用校验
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
            if constraint in ("models_owner_platform_upstream_key", "ux_models_owner_platform_upstream_lower"):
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
        supported = SPEECH_UPSTREAMS.get(kind)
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

    async def _cleanup_references(
        self, user_id: int, model_ids: Collection[str], tts_model_ids: Iterable[str],
    ) -> None:
        await self.repo.clear_model_references(model_ids, user_id)
        for tts_id in tts_model_ids:
            await clear_local_voice_profiles(self.session, user_id, tts_id)

    @staticmethod
    def _apply_platform(platform: ModelPlatform, payload: PlatformCreate) -> None:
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

    # 平台、模型与职责 CRUD
    async def create_platform(self, user: User, payload: PlatformCreate) -> None:
        revision = await self._start_edit(user)
        platform = ModelPlatform(user_id=user.id)
        self._apply_platform(platform, payload)
        self.session.add(platform)
        await self._finish_edit(revision)

    async def update_platform(self, user: User, payload: PlatformUpdate) -> ModelSaveResponse:
        revision = await self._start_edit(user)
        platform = await self._get_platform(user.id, payload.id)
        attached = await self.repo.platform_models(platform.id, user.id)
        for entry in attached:
            self._check_kind(payload.provider, entry.kind)

        previous_connection = platform.provider, platform.base_url
        self._apply_platform(platform, payload)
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
            tts_ids = [model.id for model in attached if model.kind == "tts"]
            if payload.force:
                await self._cleanup_references(user.id, model_ids, tts_ids)
            else:
                await self._check_unused(model_ids, user.id)
                await self._check_voice_references(user.id, tts_ids)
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
        tts_ids = (model.id,) if model.kind == "tts" else ()
        if payload.force:
            await self._cleanup_references(user.id, (model.id,), tts_ids)
        else:
            await self._check_unused((model.id,), user.id)
            if tts_ids:
                await self._check_voice_references(user.id, tts_ids)
        await self.session.delete(model)
        await self._finish_edit(revision)
        await cache_delete(bailian_quotas_key(platform_id))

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
