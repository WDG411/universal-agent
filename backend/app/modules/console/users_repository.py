# 控制台用户数据访问子仓储：用户查询、资料与状态修改、在线会话撤销及逻辑外键级联删号。

from datetime import datetime, timezone
from uuid import UUID

from sqlalchemy import delete, func, select, text
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.security import decrypt_password
from app.infra.redis import cache_delete, cache_session, rbac_user_roles_key
from app.modules.auth.models import LoginSession, User, UserRole
from app.modules.auth.sessions import REVOCATION_CHANNEL

from .schemas import ConsoleUserItem, UserStatus


def pick_primary_role(role_codes: list[str]) -> str:
    """将用户角色列表归一为单一主角色（兼容历史多角色记录：优先 admin，其次非 user）。"""
    if "admin" in role_codes:
        return "admin"
    for code in role_codes:
        if code != "user":
            return code
    return role_codes[0] if role_codes else "user"


class ConsoleUsersRepository:
    session: AsyncSession

    async def get_user(self, user_id: int) -> User | None:
        return await self.session.get(User, user_id)

    async def get_user_by_username(self, username: str) -> User | None:
        return await self.session.scalar(select(User).where(User.username == username))

    async def get_user_by_email(self, email: str) -> User | None:
        return await self.session.scalar(select(User).where(User.email == email))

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

        items: list[ConsoleUserItem] = []
        for u in users:
            primary = pick_primary_role(roles_by_user.get(u.id, []))
            items.append(
                ConsoleUserItem(
                    id=u.id,
                    username=u.username,
                    email=u.email,
                    password=decrypt_password(u.password_hash),
                    status="disabled" if u.status == "disabled" else "active",
                    role=primary,
                    roles=[primary],
                    active_sessions=sessions_by_user.get(u.id, 0),
                    created_at=u.created_at,
                )
            )
        return items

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
        primary = pick_primary_role(roles)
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
            email=user.email,
            password=decrypt_password(user.password_hash),
            status="disabled" if user.status == "disabled" else "active",
            role=primary,
            roles=[primary],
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

    async def update_user(
        self,
        user: User,
        *,
        username: str,
        email: str,
        status: UserStatus,
        role_code: str,
        password_hash: str | None = None,
        revoke_sessions: bool = False,
    ) -> int:
        user.username = username
        user.email = email
        user.status = status
        if password_hash is not None:
            user.password_hash = password_hash
        user.updated_at = datetime.now(timezone.utc)
        await self.session.execute(delete(UserRole).where(UserRole.user_id == user.id))
        self.session.add(UserRole(user_id=user.id, role_code=role_code))
        should_revoke = status == "disabled" or revoke_sessions
        revoked_ids = await self._revoke_active_sessions_in_tx(user.id) if should_revoke else []
        await self.session.commit()
        await cache_delete(rbac_user_roles_key(user.id))
        for sid in revoked_ids:
            await cache_session(sid, revoked=True)
        return len(revoked_ids)

    async def set_user_status(self, user: User, status: UserStatus) -> int:
        user.status = status
        user.updated_at = datetime.now(timezone.utc)
        revoked_ids = await self._revoke_active_sessions_in_tx(user.id) if status == "disabled" else []
        await self.session.commit()
        for sid in revoked_ids:
            await cache_session(sid, revoked=True)
        return len(revoked_ids)

    async def revoke_user_sessions(self, user_id: int) -> int:
        revoked_ids = await self._revoke_active_sessions_in_tx(user_id)
        await self.session.commit()
        for sid in revoked_ids:
            await cache_session(sid, revoked=True)
        return len(revoked_ids)

    async def delete_user(self, user: User) -> int:
        """遵循逻辑外键规范：在同一事务内显式撤销会话、清理全部关联子表并置空审计引用后删除用户。"""
        user_id = user.id
        revoked_ids = await self._revoke_active_sessions_in_tx(user_id)
        params = {"uid": user_id}
        cleanup_statements = (
            "DELETE FROM identity.refresh_tokens WHERE session_id IN (SELECT id FROM identity.sessions WHERE user_id = :uid)",
            "DELETE FROM identity.sessions WHERE user_id = :uid",
            "DELETE FROM identity.user_roles WHERE user_id = :uid",
            "DELETE FROM identity.voice_profiles WHERE user_id = :uid",
            "DELETE FROM conversation.run_attempts WHERE thread_id IN (SELECT id FROM conversation.threads WHERE user_id = :uid)",
            "DELETE FROM conversation.threads WHERE user_id = :uid",
            "DELETE FROM knowledge.parent_chunks WHERE doc_id IN (SELECT id FROM knowledge.documents WHERE user_id = :uid)",
            "DELETE FROM knowledge.ingestion_jobs WHERE user_id = :uid",
            "DELETE FROM knowledge.documents WHERE user_id = :uid",
            "DELETE FROM knowledge.bases WHERE user_id = :uid",
            "DELETE FROM knowledge.user_settings WHERE user_id = :uid",
            "DELETE FROM model_catalog.role_bindings WHERE user_id = :uid",
            "DELETE FROM model_catalog.models WHERE user_id = :uid",
            "DELETE FROM model_catalog.platforms WHERE user_id = :uid",
            "DELETE FROM model_catalog.revision WHERE user_id = :uid",
            "UPDATE system.settings SET updated_by = NULL WHERE updated_by = :uid",
            "UPDATE system.announcements SET created_by = NULL WHERE created_by = :uid",
        )
        for sql in cleanup_statements:
            await self.session.execute(text(sql), params)
        await self.session.delete(user)
        await self.session.commit()
        await cache_delete(rbac_user_roles_key(user_id))
        for sid in revoked_ids:
            await cache_session(sid, revoked=True)
        return len(revoked_ids)
