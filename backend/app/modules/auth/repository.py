# 认证仓储与角色权限加载：隔离用户查询、建账、角色绑定与两层解耦 Redis RBAC 缓存。

from datetime import datetime, timezone

from sqlalchemy import select
from sqlalchemy.exc import IntegrityError
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.exceptions import ConflictError
from app.infra.metrics import record_metric
from app.infra.redis import (
    RBAC_CACHE_TTL_SECONDS,
    cache_delete,
    cache_get_json,
    cache_set_json,
    rbac_role_perms_key,
    rbac_user_roles_key,
)

from .exceptions import UsernameAlreadyExistsError
from .models import RolePermission, User, UserRole

DEFAULT_USER_ROLE = "user"


async def _load_user_roles(session: AsyncSession, user_id: int) -> tuple[str, ...]:
    cache_k = rbac_user_roles_key(user_id)
    cached = await cache_get_json(cache_k)
    if isinstance(cached, list) and all(isinstance(item, str) for item in cached):
        return tuple(cached)

    stmt = (
        select(UserRole.role_code)
        .where(UserRole.user_id == user_id)
        .order_by(UserRole.role_code.asc())
    )
    rows = list((await session.scalars(stmt)).all())
    roles = tuple(rows) if rows else (DEFAULT_USER_ROLE,)
    await cache_set_json(cache_k, list(roles), ttl_seconds=RBAC_CACHE_TTL_SECONDS)
    return roles


async def _load_role_permissions(session: AsyncSession, role_code: str) -> list[str]:
    cache_k = rbac_role_perms_key(role_code)
    cached = await cache_get_json(cache_k)
    if isinstance(cached, list) and all(isinstance(item, str) for item in cached):
        return cached

    stmt = (
        select(RolePermission.permission_code)
        .where(RolePermission.role_code == role_code)
        .order_by(RolePermission.permission_code.asc())
    )
    perms = list((await session.scalars(stmt)).all())
    await cache_set_json(cache_k, perms, ttl_seconds=RBAC_CACHE_TTL_SECONDS)
    return perms


async def _load_roles_permissions(session: AsyncSession, roles: tuple[str, ...]) -> tuple[str, ...]:
    if not roles:
        return ()
    merged: set[str] = set()
    for role_code in roles:
        merged.update(await _load_role_permissions(session, role_code))
    return tuple(sorted(merged))


async def load_user_access(session: AsyncSession, user: User) -> User:
    """加载用户的角色与权限点集合并附加到 User 实例（两层解耦 Redis 缓存，故障自动回源）。"""
    roles = await _load_user_roles(session, user.id)
    permissions = await _load_roles_permissions(session, roles)
    user.set_access(roles, permissions)
    return user


class AuthRepository:
    """用户与角色数据访问层（操作 identity.users / identity.user_roles）"""

    def __init__(self, session: AsyncSession) -> None:
        self.session = session

    async def get_by_username(self, username: str) -> User | None:
        stmt = select(User).where(User.username == username)
        result = await self.session.execute(stmt)
        return result.scalar_one_or_none()

    async def get_by_email(self, email: str) -> User | None:
        stmt = select(User).where(User.email == email)
        result = await self.session.execute(stmt)
        return result.scalar_one_or_none()

    async def update_password_hash(self, user: User, password_hash: str) -> None:
        """更新用户密码密文（用于历史不可逆哈希在登录成功后无感升级为可逆密文）。"""
        user.password_hash = password_hash
        user.updated_at = datetime.now(timezone.utc)
        await self.session.commit()

    async def create_user(self, username: str, email: str, password_hash: str) -> User:
        """写入新用户记录并默认分配普通用户角色（user）；并发触发唯一约束冲突时回滚并抛出 409。"""
        user = User(username=username, email=email, password_hash=password_hash)
        self.session.add(user)
        try:
            await self.session.flush()
            self.session.add(UserRole(user_id=user.id, role_code=DEFAULT_USER_ROLE))
            await self.session.commit()
        except IntegrityError as exc:
            await self.session.rollback()
            err_msg = str(exc.orig).lower() if exc.orig else ""
            if "email" in err_msg:
                raise ConflictError("该邮箱已被注册", code="EMAIL_ALREADY_EXISTS") from exc
            raise UsernameAlreadyExistsError() from exc
        await self.session.refresh(user)
        await cache_delete(rbac_user_roles_key(user.id))
        await record_metric("new_users")
        user.set_access((DEFAULT_USER_ROLE,), ())
        return user
