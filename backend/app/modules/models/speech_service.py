# 语音模型解析与本地复刻音色清理子域服务。

from __future__ import annotations

from collections.abc import Awaitable, Callable, Collection
from dataclasses import dataclass, field
from datetime import datetime
from uuid import UUID

from sqlalchemy.ext.asyncio import AsyncSession

from app.core.config import load_merged_env
from app.core.exceptions import ApplicationError
from app.core.logging import get_logger
from app.infra.llm import ModelFactory
from app.infra.speech import SUPPORTED_ASR_MODELS, SUPPORTED_TTS_MODELS
from app.modules.auth.models import User
from app.modules.voice.references import clear_local_voice_profiles

from .catalog_sync import build_connection_spec, is_platform_available
from .models import CatalogRevision, ModelEntry
from .repository import ModelCatalogRepository
from .schemas import ClearLocalVoiceProfilesResponse, ModelKey, SpeechModelKind

logger = get_logger(__name__)

SPEECH_UPSTREAMS: dict[str, frozenset[str]] = {
    "asr": SUPPORTED_ASR_MODELS,
    "tts": SUPPORTED_TTS_MODELS,
}


def _quota_remaining(model: ModelEntry) -> int | None:
    if model.quota_exhausted:
        return 0
    if model.quota_total is None:
        return None
    return max(0, model.quota_total - max(0, model.quota_used or 0))


@dataclass(frozen=True, slots=True)
class SpeechModelOption:
    id: str
    display_name: str
    upstream_name: str
    quota_total: int | None = field(default=None, kw_only=True)
    quota_used: int = field(default=0, kw_only=True)
    quota_remaining: int | None = field(default=None, kw_only=True)
    quota_reset_policy: str | None = field(default=None, kw_only=True)
    quota_expires_at: datetime | None = field(default=None, kw_only=True)
    quota_exhausted: bool = field(default=False, kw_only=True)


@dataclass(frozen=True, slots=True)
class SpeechModelConnection(SpeechModelOption):
    platform_id: UUID
    base_url: str
    api_key: str = field(repr=False)


class SpeechCatalogService:
    """负责 ASR/TTS 语音模型清单解析、连接凭证读取与本地复刻音色引用清理。"""

    def __init__(
        self,
        session: AsyncSession,
        repo: ModelCatalogRepository,
        *,
        get_model: Callable[[int, str], Awaitable[ModelEntry]],
        start_edit: Callable[[User], Awaitable[CatalogRevision]],
    ) -> None:
        self.session = session
        self.repo = repo
        self._get_model = get_model
        self._start_edit = start_edit

    async def lock_for_speech(self, user_id: int) -> None:
        """Hold a shared catalog lock until the caller's short transaction closes."""
        await self.repo.revision(user_id)

    async def list_speech_models(self, user_id: int, kind: SpeechModelKind) -> list[SpeechModelOption]:
        """List enabled, configured speech models without exposing credentials."""
        return [
            SpeechModelOption(
                model.id,
                model.display_name,
                model.upstream_name,
                quota_total=model.quota_total,
                quota_used=model.quota_used or 0,
                quota_remaining=_quota_remaining(model),
                quota_reset_policy=model.quota_reset_policy,
                quota_expires_at=model.quota_expires_at,
                quota_exhausted=bool(model.quota_exhausted),
            )
            for model, platform in await self.repo.speech_models(user_id, kind, SPEECH_UPSTREAMS[kind])
            if is_platform_available(platform)
        ]

    async def resolve_speech_models(
        self,
        user_id: int,
        model_ids: Collection[str],
        kind: SpeechModelKind,
        *,
        require_enabled: bool = True,
    ) -> dict[str, SpeechModelConnection]:
        """按 model_ids 批量解析可用语音模型连接凭证，消除并发探测时的 N+1 数据库查询。"""
        unique_ids = tuple(dict.fromkeys(model_ids))
        if not unique_ids:
            return {}
        rows = await self.repo.speech_models(
            user_id, kind, SPEECH_UPSTREAMS[kind], model_ids=unique_ids, require_enabled=require_enabled,
        )
        if not rows:
            return {}
        env = load_merged_env()
        resolved: dict[str, SpeechModelConnection] = {}
        for model, platform in rows:
            if not is_platform_available(platform):
                continue
            api_key, base_url = ModelFactory.resolve_auth(build_connection_spec(platform), env)
            resolved[model.id] = SpeechModelConnection(
                model.id, model.display_name, model.upstream_name, platform.id, base_url, api_key,
            )
        return resolved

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
            user_id, kind, SPEECH_UPSTREAMS[kind], model_id=model_id, require_enabled=require_enabled,
        )
        if not rows:
            raise ApplicationError("请选择可用且类型匹配的语音模型", status_code=422, code="INVALID_SPEECH_MODEL")
        model, platform = rows[0]
        env = load_merged_env()
        if not is_platform_available(platform):
            raise ApplicationError("语音模型平台缺少可用的凭证", status_code=503, code="SPEECH_MODEL_UNAVAILABLE")
        api_key, base_url = ModelFactory.resolve_auth(build_connection_spec(platform), env)
        return SpeechModelConnection(model.id, model.display_name, model.upstream_name, platform.id, base_url, api_key)

    async def clear_local_voice_profiles(self, user: User, payload: ModelKey) -> ClearLocalVoiceProfilesResponse:
        await self._start_edit(user)
        model = await self._get_model(user.id, payload.id)
        if model.kind != "tts":
            raise ApplicationError("只能清理语音合成模型的音色引用", status_code=422, code="INVALID_SPEECH_MODEL")
        removed = await clear_local_voice_profiles(self.session, user.id, model.id)
        await self.session.commit()
        logger.info("用户清理模型的本地音色记录", user_id=user.id, model_id=payload.id, removed=removed)
        return ClearLocalVoiceProfilesResponse(removed_voice_profiles=removed)
