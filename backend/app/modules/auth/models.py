# 账户与 RBAC ORM 模型（位于 identity Schema）。对外响应由 UserInfo 安全视图筛选字段。
# 全库遵循逻辑外键规范，不声明物理 ForeignKey 约束，关联清理在应用层事务中显式完成。

from datetime import datetime
from uuid import UUID

from sqlalchemy import BigInteger, Boolean, DateTime, Identity, LargeBinary, String, Text, Uuid, func
from sqlalchemy.dialects.postgresql import INET
from sqlalchemy.orm import Mapped, mapped_column

from app.common.models import Base, TimestampMixin


class User(TimestampMixin, Base):
    """用户账户表 ORM 模型。"""

    __tablename__ = "users"
    __table_args__ = {"schema": "identity"}

    id: Mapped[int] = mapped_column(BigInteger, Identity(always=True), primary_key=True)
    username: Mapped[str] = mapped_column(String(80), unique=True, nullable=False)
    email: Mapped[str] = mapped_column(String(255), unique=True, nullable=False)
    password_hash: Mapped[str] = mapped_column(String(255), nullable=False)
    status: Mapped[str] = mapped_column(String(30), nullable=False, default="active")
    last_login_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True), nullable=True)
    # 覆写 TimestampMixin，交由 PostgreSQL trg_users_touch_updated_at 守卫触发器维护（仅更新 last_login_at 时不刷新）。
    updated_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now(), nullable=False)

    # 运行时由鉴权层从 identity.user_roles / role_permissions 实时填充，不写入数据库列。
    @property
    def roles(self) -> list[str]:
        return list(getattr(self, "_roles", ()))

    @property
    def permissions(self) -> list[str]:
        return list(getattr(self, "_permissions", ()))

    def set_access(self, roles: tuple[str, ...], permissions: tuple[str, ...]) -> None:
        self._roles = roles
        self._permissions = permissions

    def has_role(self, role_code: str) -> bool:
        return role_code in getattr(self, "_roles", ())

    def has_permission(self, permission_code: str) -> bool:
        return permission_code in getattr(self, "_permissions", ())


class Role(Base):
    """系统角色表（identity.roles）。"""

    __tablename__ = "roles"
    __table_args__ = {"schema": "identity"}

    code: Mapped[str] = mapped_column(String(40), primary_key=True)
    name: Mapped[str] = mapped_column(String(80), nullable=False)
    description: Mapped[str] = mapped_column(String(255), nullable=False, default="")
    is_system: Mapped[bool] = mapped_column(Boolean, nullable=False, default=True)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())


class Permission(Base):
    """权限点定义表（identity.permissions）。"""

    __tablename__ = "permissions"
    __table_args__ = {"schema": "identity"}

    code: Mapped[str] = mapped_column(String(80), primary_key=True)
    description: Mapped[str] = mapped_column(String(255), nullable=False, default="")
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())


class RolePermission(Base):
    """角色与权限点关联表（identity.role_permissions，逻辑外键关联 roles / permissions）。"""

    __tablename__ = "role_permissions"
    __table_args__ = {"schema": "identity"}

    role_code: Mapped[str] = mapped_column(String(40), primary_key=True)
    permission_code: Mapped[str] = mapped_column(String(80), primary_key=True)


class UserRole(Base):
    """用户与角色关联表（identity.user_roles，逻辑外键关联 users / roles）。"""

    __tablename__ = "user_roles"
    __table_args__ = {"schema": "identity"}

    user_id: Mapped[int] = mapped_column(BigInteger, primary_key=True)
    role_code: Mapped[str] = mapped_column(String(40), primary_key=True)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())


class LoginSession(Base):
    __tablename__ = "sessions"
    __table_args__ = {"schema": "identity"}

    id: Mapped[UUID] = mapped_column(Uuid, primary_key=True)
    user_id: Mapped[int] = mapped_column(BigInteger, nullable=False)
    ip_address: Mapped[str | None] = mapped_column(INET, nullable=True)
    user_agent: Mapped[str | None] = mapped_column(Text, nullable=True)
    last_seen_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True), nullable=True)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())
    expires_at: Mapped[datetime] = mapped_column(DateTime(timezone=True))
    revoked_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True))


class RefreshCredential(Base):
    __tablename__ = "refresh_tokens"
    __table_args__ = {"schema": "identity"}

    token_hash: Mapped[bytes] = mapped_column(LargeBinary, primary_key=True)
    session_id: Mapped[UUID] = mapped_column(Uuid, nullable=False)
    issued_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())
    used_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True))
