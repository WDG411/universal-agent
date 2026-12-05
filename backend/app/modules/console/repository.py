# 系统控制台数据访问层：查询与变更用户、RBAC 角色权限、受控接口、系统公告与发信邮箱池。

from datetime import datetime, timezone
from uuid import UUID

from sqlalchemy import delete, func, select, text
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.security import decrypt_password
from app.infra.redis import (
    SYSTEM_SETTING_CACHE_TTL_SECONDS,
    active_announcements_key,
    cache_delete,
    cache_get_json,
    cache_session,
    cache_set_json,
    rbac_role_perms_key,
    rbac_user_roles_key,
    system_setting_key,
)
from app.modules.auth.models import LoginSession, Permission, Role, RolePermission, User, UserRole
from app.modules.auth.sessions import REVOCATION_CHANNEL

from .models import SystemAnnouncement, SystemMailAccount, SystemSetting
from .schemas import ConsoleUserItem, RoleItem, UserStatus


def pick_primary_role(role_codes: list[str]) -> str:
    """将用户角色列表归一为单一主角色（兼容历史多角色记录：优先 admin，其次非 user）。"""
    if "admin" in role_codes:
        return "admin"
    for code in role_codes:
        if code != "user":
            return code
    return role_codes[0] if role_codes else "user"


class ConsoleRepository:
    def __init__(self, session: AsyncSession) -> None:
        self.session = session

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

    # -------------------------------------------------------------------------
    # RBAC 角色与权限管理
    # -------------------------------------------------------------------------

    async def list_permissions(self) -> list[Permission]:
        return list((await self.session.scalars(select(Permission).order_by(Permission.code.asc()))).all())

    async def existing_permission_codes(self, codes: set[str]) -> set[str]:
        if not codes:
            return set()
        rows = (await self.session.scalars(select(Permission.code).where(Permission.code.in_(codes)))).all()
        return set(rows)

    async def existing_role_codes(self, codes: set[str]) -> set[str]:
        if not codes:
            return set()
        rows = (await self.session.scalars(select(Role.code).where(Role.code.in_(codes)))).all()
        return set(rows)

    async def get_role(self, code: str) -> Role | None:
        return await self.session.get(Role, code)

    async def list_roles(self) -> list[RoleItem]:
        roles = list((await self.session.scalars(select(Role).order_by(Role.is_system.desc(), Role.code.asc()))).all())
        if not roles:
            return []
        role_codes = [r.code for r in roles]

        perm_rows = (
            await self.session.execute(
                select(RolePermission.role_code, RolePermission.permission_code)
                .where(RolePermission.role_code.in_(role_codes))
                .order_by(RolePermission.permission_code.asc())
            )
        ).all()
        perms_by_role: dict[str, list[str]] = {}
        for role_code, perm_code in perm_rows:
            perms_by_role.setdefault(role_code, []).append(perm_code)

        user_counts = (
            await self.session.execute(
                select(UserRole.role_code, func.count(UserRole.user_id))
                .where(UserRole.role_code.in_(role_codes))
                .group_by(UserRole.role_code)
            )
        ).all()
        counts_by_role = {role_code: int(count) for role_code, count in user_counts}

        return [
            RoleItem(
                code=r.code,
                name=r.name,
                description=r.description,
                is_system=r.is_system,
                permissions=perms_by_role.get(r.code, []),
                user_count=counts_by_role.get(r.code, 0),
                created_at=r.created_at,
            )
            for r in roles
        ]

    async def get_role_item(self, code: str) -> RoleItem | None:
        role = await self.get_role(code)
        if role is None:
            return None
        permissions = list(
            (
                await self.session.scalars(
                    select(RolePermission.permission_code)
                    .where(RolePermission.role_code == code)
                    .order_by(RolePermission.permission_code.asc())
                )
            ).all()
        )
        user_count = int(
            await self.session.scalar(
                select(func.count(UserRole.user_id)).where(UserRole.role_code == code)
            )
            or 0
        )
        return RoleItem(
            code=role.code,
            name=role.name,
            description=role.description,
            is_system=role.is_system,
            permissions=permissions,
            user_count=user_count,
            created_at=role.created_at,
        )

    async def create_role(
        self, *, code: str, name: str, description: str, permissions: list[str],
    ) -> RoleItem:
        now = datetime.now(timezone.utc)
        role = Role(
            code=code,
            name=name.strip(),
            description=description.strip(),
            is_system=False,
            created_at=now,
        )
        self.session.add(role)
        await self.session.flush()
        for perm_code in sorted(set(permissions)):
            self.session.add(RolePermission(role_code=code, permission_code=perm_code))
        await self.session.commit()
        await cache_delete(rbac_role_perms_key(code))
        item = await self.get_role_item(code)
        assert item is not None
        return item

    async def update_role(
        self, role: Role, *, name: str, description: str, permissions: list[str],
    ) -> RoleItem:
        role.name = name.strip()
        role.description = description.strip()
        await self.session.execute(delete(RolePermission).where(RolePermission.role_code == role.code))
        for perm_code in sorted(set(permissions)):
            self.session.add(RolePermission(role_code=role.code, permission_code=perm_code))
        await self.session.commit()
        await cache_delete(rbac_role_perms_key(role.code))
        item = await self.get_role_item(role.code)
        assert item is not None
        return item

    async def delete_role(self, role: Role) -> None:
        role_code = role.code
        await self.session.execute(delete(RolePermission).where(RolePermission.role_code == role_code))
        await self.session.execute(delete(UserRole).where(UserRole.role_code == role_code))
        await self.session.delete(role)
        await self.session.commit()
        await cache_delete(rbac_role_perms_key(role_code))

    async def get_user_roles(self, user_id: int) -> list[str]:
        return list(
            (
                await self.session.scalars(
                    select(UserRole.role_code)
                    .where(UserRole.user_id == user_id)
                    .order_by(UserRole.role_code.asc())
                )
            ).all()
        )

    async def count_users_with_role(self, role_code: str) -> int:
        return int(
            await self.session.scalar(
                select(func.count(UserRole.user_id)).where(UserRole.role_code == role_code)
            )
            or 0
        )

    async def set_user_roles(self, user_id: int, role_codes: list[str]) -> None:
        primary = pick_primary_role(role_codes)
        await self.session.execute(delete(UserRole).where(UserRole.user_id == user_id))
        self.session.add(UserRole(user_id=user_id, role_code=primary))
        await self.session.commit()
        await cache_delete(rbac_user_roles_key(user_id))

    # -------------------------------------------------------------------------
    # 系统公告
    # -------------------------------------------------------------------------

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
        await cache_delete(active_announcements_key())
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
        await cache_delete(active_announcements_key())
        return record

    async def toggle_announcement(self, record: SystemAnnouncement, published: bool) -> SystemAnnouncement:
        record.published = published
        record.updated_at = datetime.now(timezone.utc)
        await self.session.commit()
        await self.session.refresh(record)
        await cache_delete(active_announcements_key())
        return record

    async def delete_announcement(self, record: SystemAnnouncement) -> None:
        await self.session.delete(record)
        await self.session.commit()
        await cache_delete(active_announcements_key())

    # -------------------------------------------------------------------------
    # 发信邮箱池（system.mail_accounts）
    # -------------------------------------------------------------------------

    async def list_mail_accounts(self) -> list[SystemMailAccount]:
        stmt = select(SystemMailAccount).order_by(
            SystemMailAccount.priority.asc(),
            SystemMailAccount.created_at.asc(),
        )
        return list((await self.session.scalars(stmt)).all())

    async def get_mail_account(self, account_id: UUID) -> SystemMailAccount | None:
        return await self.session.get(SystemMailAccount, account_id)

    async def create_mail_account(
        self,
        *,
        name: str,
        smtp_host: str,
        smtp_port: int,
        use_tls: bool,
        username: str,
        password_ciphertext: bytes,
        from_email: str,
        from_name: str,
        enabled: bool,
        priority: int,
    ) -> SystemMailAccount:
        now = datetime.now(timezone.utc)
        record = SystemMailAccount(
            name=name.strip(),
            smtp_host=smtp_host.strip(),
            smtp_port=smtp_port,
            use_tls=use_tls,
            username=username.strip(),
            password_ciphertext=password_ciphertext,
            from_email=from_email,
            from_name=from_name.strip(),
            enabled=enabled,
            priority=priority,
            created_at=now,
            updated_at=now,
        )
        self.session.add(record)
        await self.session.commit()
        await self.session.refresh(record)
        return record

    async def update_mail_account(
        self,
        record: SystemMailAccount,
        *,
        name: str,
        smtp_host: str,
        smtp_port: int,
        use_tls: bool,
        username: str,
        password_ciphertext: bytes | None,
        from_email: str,
        from_name: str,
        enabled: bool,
        priority: int,
    ) -> SystemMailAccount:
        record.name = name.strip()
        record.smtp_host = smtp_host.strip()
        record.smtp_port = smtp_port
        record.use_tls = use_tls
        record.username = username.strip()
        if password_ciphertext is not None:
            record.password_ciphertext = password_ciphertext
        record.from_email = from_email
        record.from_name = from_name.strip()
        record.enabled = enabled
        record.priority = priority
        record.updated_at = datetime.now(timezone.utc)
        await self.session.commit()
        await self.session.refresh(record)
        return record

    async def toggle_mail_account(self, record: SystemMailAccount, enabled: bool) -> SystemMailAccount:
        record.enabled = enabled
        record.updated_at = datetime.now(timezone.utc)
        await self.session.commit()
        await self.session.refresh(record)
        return record

    async def delete_mail_account(self, record: SystemMailAccount) -> None:
        await self.session.delete(record)
        await self.session.commit()


REGISTRATION_ENABLED_KEY = "registration_enabled"


async def is_registration_enabled(session: AsyncSession) -> bool:
    """查询系统注册接口开关（带 Redis 缓存）；未配置时默认开放。"""
    cache_k = system_setting_key(REGISTRATION_ENABLED_KEY)
    cached = await cache_get_json(cache_k)
    if isinstance(cached, dict) and "value" in cached:
        return bool(cached["value"])

    record = await session.get(SystemSetting, REGISTRATION_ENABLED_KEY)
    enabled = True if record is None else bool(record.value)
    await cache_set_json(cache_k, {"value": enabled}, ttl_seconds=SYSTEM_SETTING_CACHE_TTL_SECONDS)
    return enabled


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
    await cache_delete(system_setting_key(key))
    return record
