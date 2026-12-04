# 账户与 RBAC 角色/权限数据访问层。注册始终只分配普通用户角色，管理员由数据库手动赋予。

from sqlalchemy import select
from sqlalchemy.exc import IntegrityError
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.exceptions import ConflictError

from .exceptions import UsernameAlreadyExistsError
from .models import RolePermission, User, UserRole

DEFAULT_USER_ROLE = "user"


async def load_user_access(session: AsyncSession, user: User) -> User:
    """从数据库实时加载用户的角色与权限点集合并附加到 User 实例。"""
    role_rows = await session.scalars(
        select(UserRole.role_code)
        .where(UserRole.user_id == user.id)
        .order_by(UserRole.role_code)
    )
    roles = tuple(role_rows.all())
    if roles:
        perm_rows = await session.scalars(
            select(RolePermission.permission_code)
            .where(RolePermission.role_code.in_(roles))
            .distinct()
            .order_by(RolePermission.permission_code)
        )
        permissions = tuple(perm_rows.all())
    else:
        permissions = ()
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
        user.set_access((DEFAULT_USER_ROLE,), ())
        return user
