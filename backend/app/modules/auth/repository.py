# 账户与 RBAC 角色/权限数据访问层。注册始终只分配普通用户角色，管理员由数据库手动赋予。

from datetime import datetime, timezone

from sqlalchemy import select
from sqlalchemy.exc import IntegrityError
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.exceptions import ConflictError
from app.infra.analytics import record_metric
from app.infra.redis import (
    RBAC_CACHE_TTL_SECONDS,
    cache_delete,
    cache_get_json,
    cache_mget_json,
    cache_set_json,
    console_roles_key,
    rbac_role_perms_key,
    rbac_user_roles_key,
)

from .exceptions import UsernameAlreadyExistsError
from .models import RolePermission, User, UserRole

DEFAULT_USER_ROLE = "user"


async def _load_user_roles(session: AsyncSession, user_id: int) -> tuple[str, ...]:
    """优先从 Redis 读取用户角色列表；未命中或异常时回源 PostgreSQL 并回填缓存。"""
    key = rbac_user_roles_key(user_id)
    cached = await cache_get_json(key)
    if isinstance(cached, list) and all(isinstance(item, str) for item in cached):
        return tuple(cached)

    role_rows = await session.scalars(
        select(UserRole.role_code)
        .where(UserRole.user_id == user_id)
        .order_by(UserRole.role_code)
    )
    roles = tuple(role_rows.all())
    await cache_set_json(key, list(roles), ttl_seconds=RBAC_CACHE_TTL_SECONDS)
    return roles


async def _load_roles_permissions(session: AsyncSession, roles: tuple[str, ...]) -> tuple[str, ...]:
    """按角色维度批量读取 Redis 权限缓存，未命中的角色一次性回源 PostgreSQL 并分别回填。"""
    if not roles:
        return ()

    keys = [rbac_role_perms_key(role_code) for role_code in roles]
    cached_values = await cache_mget_json(keys)

    perm_set: set[str] = set()
    missing_roles: list[str] = []
    for role_code, cached in zip(roles, cached_values, strict=True):
        if isinstance(cached, list) and all(isinstance(item, str) for item in cached):
            perm_set.update(cached)
        else:
            missing_roles.append(role_code)

    if missing_roles:
        rows = (
            await session.execute(
                select(RolePermission.role_code, RolePermission.permission_code)
                .where(RolePermission.role_code.in_(missing_roles))
                .order_by(RolePermission.permission_code)
            )
        ).all()
        by_role: dict[str, list[str]] = {role_code: [] for role_code in missing_roles}
        for role_code, perm_code in rows:
            by_role[role_code].append(perm_code)
            perm_set.add(perm_code)
        for role_code, perm_list in by_role.items():
            await cache_set_json(
                rbac_role_perms_key(role_code),
                perm_list,
                ttl_seconds=RBAC_CACHE_TTL_SECONDS,
            )

    return tuple(sorted(perm_set))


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
        await cache_delete(rbac_user_roles_key(user.id), console_roles_key())
        await record_metric("new_users")
        user.set_access((DEFAULT_USER_ROLE,), ())
        return user
