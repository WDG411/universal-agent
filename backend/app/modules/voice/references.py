from collections.abc import Iterable

from sqlalchemy import delete, func, select
from sqlalchemy.ext.asyncio import AsyncSession

from .repository import VoiceProfile


async def voice_profile_models(session: AsyncSession, user_id: int, model_ids: Iterable[str]) -> list[str]:
    """Return which of these TTS models are referenced by the owner's stored voices."""
    ids = tuple(model_ids)
    if not ids:
        return []
    models = await session.scalars(
        select(VoiceProfile.model_id)
        .where(VoiceProfile.user_id == user_id, VoiceProfile.model_id.in_(ids))
        .distinct()
        .order_by(VoiceProfile.model_id)
    )
    return list(models)


async def clear_local_voice_profiles(session: AsyncSession, user_id: int, model_id: str) -> int:
    """Clear local references for one owned model. Caller holds the catalog write lock."""
    removed = (
        delete(VoiceProfile)
        .where(VoiceProfile.user_id == user_id, VoiceProfile.model_id == model_id)
        .returning(VoiceProfile.id)
        .cte("removed")
    )
    return int(await session.scalar(select(func.count()).select_from(removed)) or 0)
