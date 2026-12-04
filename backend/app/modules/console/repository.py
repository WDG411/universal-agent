# 系统控制台数据访问层：查询全站用户、角色与活跃会话，并在单事务内同步撤销会话与通知。

from datetime import datetime, timezone
from uuid import UUID

from sqlalchemy import func, select, text
from sqlalchemy.ext.asyncio import AsyncSession

from app.infra.redis import cache_session
from app.modules.auth.models import LoginSession, User, UserRole
from app.modules.auth.sessions import REVOCATION_CHANNEL

from .models import SystemAnnouncement, SystemSetting
from .schemas import ConsoleUserItem, UserStatus


class ConsoleRepository:
    def __init__(self, session: AsyncSession) -> None:
        self.session = session

    async def get_user(self, user_id: int) -> User | None:
        return await self.session.get(User, user_id)

    async def list_users(self) -> list[ConsoleUserItem]:
        users = list((await self.session.scalars(select(User).order_by(User.id.asc()))).all())
        if not users:
            return []

        user_ids = [u.id for u in users]
        role_rows = (
            await self.session.execute(
                select(UserRole.user_id, UserRole.role_code)
                .where(UserRole.user_id.in_(user_ids))
                .order_by(UserRole.role_code.asc())
            )
        ).all()
        roles_by_user: dict[int, list[str]] = {}
        for uid, role_code in role_rows:
            roles_by_user.setdefault(uid, []).append(role_code)

        session_rows = (
            await self.session.execute(
                select(LoginSession.user_id, func.count(LoginSession.id))
                .where(
                    LoginSession.user_id.in_(user_ids),
                    LoginSession.revoked_at.is_(None),
                    LoginSession.expires_at > func.now(),
                )
                .group_by(LoginSession.user_id)
            )
        ).all()
        sessions_by_user = {uid: int(count) for uid, count in session_rows}

        return [
            ConsoleUserItem(
                id=u.id,
                username=u.username,
                status="disabled" if u.status == "disabled" else "active",
                roles=roles_by_user.get(u.id, []),
                active_sessions=sessions_by_user.get(u.id, 0),
                created_at=u.created_at,
            )
            for u in users
        ]

    async def get_user_item(self, user_id: int) -> ConsoleUserItem | None:
        user = await self.get_user(user_id)
        if user is None:
            return None
        roles = list(
            (
                await self.session.scalars(
                    select(UserRole.role_code)
                    .where(UserRole.user_id == user_id)
                    .order_by(UserRole.role_code.asc())
                )
            ).all()
        )
        active_sessions = int(
            await self.session.scalar(
                select(func.count(LoginSession.id)).where(
                    LoginSession.user_id == user_id,
                    LoginSession.revoked_at.is_(None),
                    LoginSession.expires_at > func.now(),
                )
            )
            or 0
        )
        return ConsoleUserItem(
            id=user.id,
            username=user.username,
            status="disabled" if user.status == "disabled" else "active",
            roles=roles,
            active_sessions=active_sessions,
            created_at=user.created_at,
        )

    async def _revoke_active_sessions_in_tx(self, user_id: int) -> list[UUID]:
        now = datetime.now(timezone.utc)
        sessions = list(
            (
                await self.session.scalars(
                    select(LoginSession).where(
                        LoginSession.user_id == user_id,
                        LoginSession.revoked_at.is_(None),
                        LoginSession.expires_at > func.now(),
                    )
                )
            ).all()
        )
        revoked_ids: list[UUID] = []
        for login_session in sessions:
            login_session.revoked_at = now
            revoked_ids.append(login_session.id)
            await self.session.execute(
                text("SELECT pg_notify(:channel, :sid)"),
                {"channel": REVOCATION_CHANNEL, "sid": str(login_session.id)},
            )
        return revoked_ids

    async def set_user_status(self, user: User, status: UserStatus) -> int:
        user.status = status
        user.updated_at = datetime.now(timezone.utc)
        revoked_ids = await self._revoke_active_sessions_in_tx(user.id) if status == "disabled" else []
        await self.session.commit()
        for sid in revoked_ids:
            await cache_session(sid, revoked=True)
        return len(revoked_ids)

    async def list_announcements(self, *, published_only: bool = False) -> list[SystemAnnouncement]:
        stmt = select(SystemAnnouncement)
        if published_only:
            stmt = stmt.where(SystemAnnouncement.published.is_(True))
        stmt = stmt.order_by(SystemAnnouncement.updated_at.desc())
        return list((await self.session.scalars(stmt)).all())

    async def get_announcement(self, announcement_id: UUID) -> SystemAnnouncement | None:
        return await self.session.get(SystemAnnouncement, announcement_id)

    async def create_announcement(
        self, *, title: str, content: str, level: str, published: bool, created_by: int,
    ) -> SystemAnnouncement:
        now = datetime.now(timezone.utc)
        record = SystemAnnouncement(
            title=title.strip(),
            content=content.strip(),
            level=level,
            published=published,
            created_by=created_by,
            created_at=now,
            updated_at=now,
        )
        self.session.add(record)
        await self.session.commit()
        await self.session.refresh(record)
        return record

    async def update_announcement(
        self, record: SystemAnnouncement, *, title: str, content: str, level: str, published: bool,
    ) -> SystemAnnouncement:
        record.title = title.strip()
        record.content = content.strip()
        record.level = level
        record.published = published
        record.updated_at = datetime.now(timezone.utc)
        await self.session.commit()
        await self.session.refresh(record)
        return record

    async def toggle_announcement(self, record: SystemAnnouncement, published: bool) -> SystemAnnouncement:
        record.published = published
        record.updated_at = datetime.now(timezone.utc)
        await self.session.commit()
        await self.session.refresh(record)
        return record

    async def delete_announcement(self, record: SystemAnnouncement) -> None:
        await self.session.delete(record)
        await self.session.commit()

    async def revoke_user_sessions(self, user_id: int) -> int:
        revoked_ids = await self._revoke_active_sessions_in_tx(user_id)
        await self.session.commit()
        for sid in revoked_ids:
            await cache_session(sid, revoked=True)
        return len(revoked_ids)


REGISTRATION_ENABLED_KEY = "registration_enabled"


async def is_registration_enabled(session: AsyncSession) -> bool:
    """查询系统注册接口开关；未配置时默认开放。"""
    record = await session.get(SystemSetting, REGISTRATION_ENABLED_KEY)
    if record is None:
        return True
    return bool(record.value)


async def get_system_setting(session: AsyncSession, key: str) -> SystemSetting | None:
    return await session.get(SystemSetting, key)


async def upsert_system_setting(session: AsyncSession, key: str, value: object, *, updated_by: int) -> SystemSetting:
    now = datetime.now(timezone.utc)
    record = await session.get(SystemSetting, key)
    if record is None:
        record = SystemSetting(key=key, value=value, updated_at=now, updated_by=updated_by)
        session.add(record)
    else:
        record.value = value
        record.updated_at = now
        record.updated_by = updated_by
    await session.commit()
    await session.refresh(record)
    return record
