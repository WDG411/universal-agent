from datetime import datetime
from uuid import UUID, uuid4

from sqlalchemy import DateTime, ForeignKey, ForeignKeyConstraint, String, Text, delete, func, select, update
from sqlalchemy.ext.asyncio import AsyncSession
from sqlalchemy.orm import Mapped, mapped_column

from app.common.models import Base

from .schemas import VoiceStatus


class VoiceProfile(Base):
    __tablename__ = "voice_profiles"
    __table_args__ = (
        ForeignKeyConstraint(
            ("user_id", "model_id"),
            ("model_catalog.models.user_id", "model_catalog.models.id"),
            deferrable=True,
            initially="DEFERRED",
        ),
        {"schema": "identity"},
    )

    id: Mapped[UUID] = mapped_column(primary_key=True)
    user_id: Mapped[int] = mapped_column(ForeignKey("identity.users.id", ondelete="CASCADE"))
    model_id: Mapped[str] = mapped_column(Text)
    name: Mapped[str] = mapped_column(String(80))
    upstream_voice_id: Mapped[str] = mapped_column(Text)
    status: Mapped[VoiceStatus] = mapped_column(String(16))
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())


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

    async def add(self, user_id: int, model_id: str, name: str, upstream_voice_id: str) -> VoiceProfile:
        profile = VoiceProfile(
            id=uuid4(), user_id=user_id, model_id=model_id, name=name,
            upstream_voice_id=upstream_voice_id, status="pending",
        )
        self.session.add(profile)
        await self.session.flush()
        return profile

    async def finish_enrollment(self, user_id: int, voice_id: UUID, status: VoiceStatus) -> None:
        await self.session.execute(
            update(VoiceProfile)
            .where(
                VoiceProfile.user_id == user_id, VoiceProfile.id == voice_id, VoiceProfile.status == "pending",
            )
            .values(status=status)
        )

    async def delete(self, user_id: int, voice_id: UUID) -> bool:
        removed = await self.session.scalar(
            delete(VoiceProfile).where(VoiceProfile.user_id == user_id, VoiceProfile.id == voice_id)
            .returning(VoiceProfile.id)
        )
        return removed is not None
