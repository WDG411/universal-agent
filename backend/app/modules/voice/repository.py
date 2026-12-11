from datetime import datetime
from uuid import UUID, uuid4

from sqlalchemy import BigInteger, DateTime, String, Text, delete, func, select, update
from sqlalchemy.ext.asyncio import AsyncSession
from sqlalchemy.orm import Mapped, mapped_column

from app.common.models import Base

from .schemas import VoiceStatus


class VoiceProfile(Base):
    """私有复刻音色表（user_id / model_id 采用逻辑外键关联 identity.users / model_catalog.models）。"""

    __tablename__ = "voice_profiles"
    __table_args__ = {"schema": "identity"}

    id: Mapped[UUID] = mapped_column(primary_key=True)
    user_id: Mapped[int] = mapped_column(BigInteger, nullable=False)
    model_id: Mapped[str] = mapped_column(Text, nullable=False)
    name: Mapped[str] = mapped_column(String(80))
    upstream_voice_id: Mapped[str] = mapped_column(Text)
    status: Mapped[VoiceStatus] = mapped_column(String(16))
    error_message: Mapped[str | None] = mapped_column(String(500), nullable=True)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())
    updated_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now(), onupdate=func.now())


class VoiceProfileRepository:
    def __init__(self, session: AsyncSession) -> None:
        self.session = session

    async def list_owned(self, user_id: int) -> list[VoiceProfile]:
        result = await self.session.scalars(
            select(VoiceProfile).where(VoiceProfile.user_id == user_id)
            .order_by(VoiceProfile.created_at.desc(), VoiceProfile.id)
        )
        return list(result)

    async def get_owned(self, user_id: int, voice_id: UUID) -> VoiceProfile | None:
        return await self.session.scalar(
            select(VoiceProfile).where(VoiceProfile.user_id == user_id, VoiceProfile.id == voice_id)
        )

    async def add(
        self,
        user_id: int,
        model_id: str,
        name: str,
        upstream_voice_id: str,
        *,
        status: VoiceStatus = "pending",
        voice_id: UUID | None = None,
    ) -> VoiceProfile:
        profile = VoiceProfile(
            id=voice_id or uuid4(),
            user_id=user_id,
            model_id=model_id,
            name=name,
            upstream_voice_id=upstream_voice_id,
            status=status,
        )
        self.session.add(profile)
        await self.session.flush()
        return profile

    async def finish_enrollment(
        self,
        user_id: int,
        voice_id: UUID,
        status: VoiceStatus,
        *,
        error_message: str | None = None,
    ) -> None:
        trimmed_error = error_message[:500] if (status == "failed" and error_message) else None
        await self.session.execute(
            update(VoiceProfile)
            .where(
                VoiceProfile.user_id == user_id, VoiceProfile.id == voice_id, VoiceProfile.status == "pending",
            )
            .values(status=status, error_message=trimmed_error, updated_at=func.now())
        )

    async def delete(self, user_id: int, voice_id: UUID) -> bool:
        removed = await self.session.scalar(
            delete(VoiceProfile).where(VoiceProfile.user_id == user_id, VoiceProfile.id == voice_id)
            .returning(VoiceProfile.id)
        )
        return removed is not None
