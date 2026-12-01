# 账户表持久化用户名、密码哈希和账号状态。对外响应由安全视图筛选字段。

# 导入 SQLAlchemy 大整型主键与字符串列类型
from datetime import datetime  # 持久化会话签发、到期和撤销时间。
from uuid import UUID  # 登录会话采用随机标识。

from sqlalchemy import BigInteger, Boolean, DateTime, ForeignKey, Identity, LargeBinary, String, Uuid, func  # 引入供本文件共用的 BigInteger、Boolean、Identity、String。
# 导入 ORM 强类型字段标注与列定义函数
from sqlalchemy.orm import Mapped, mapped_column  # 映射 ORM 字段与数据库列。

# 认证 ORM 使用共用基类，账户数据位于 identity Schema。
from app.common.models import Base, TimestampMixin  # 引入供本文件共用的 Base、TimestampMixin。


class User(TimestampMixin, Base):  # 定义 User 的数据结构与行为。
    """用户账户表 ORM 模型。"""

    __tablename__ = "users"  # 设置__tablename__。
    __table_args__ = {"schema": "identity"}  # 设置__table_args__。

    # 自增主键 ID
    id: Mapped[int] = mapped_column(BigInteger, Identity(always=True), primary_key=True)  # 为id映射 ORM 字段与数据库列。
    # 唯一登录用户名，最长 80 字符
    username: Mapped[str] = mapped_column(String(80), unique=True, nullable=False)  # 为username映射 ORM 字段与数据库列。
    # 使用 Argon2 计算的密码哈希，用于登录校验。
    password_hash: Mapped[str] = mapped_column(String(255), nullable=False)  # 为password_hash映射 ORM 字段与数据库列。
    # 账户状态（active / disabled），默认启用
    status: Mapped[str] = mapped_column(String(30), nullable=False, default="active")  # 为当前状态映射 ORM 字段与数据库列。
    # 模型目录管理员标记。仅本机开发首位注册者自动获得。
    is_admin: Mapped[bool] = mapped_column(Boolean, default=False)  # 为is_admin映射 ORM 字段与数据库列。

class LoginSession(Base):  # 保存一次登录及其刷新家族。
    __tablename__ = "sessions"  # 登录会话表。
    __table_args__ = {"schema": "identity"}  # 与账户同一认证边界。
    id: Mapped[UUID] = mapped_column(Uuid, primary_key=True)  # 对应 JWT 的 sid。
    user_id: Mapped[int] = mapped_column(ForeignKey("identity.users.id", ondelete="CASCADE"))  # 会话归属。
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())  # 登录时间。
    expires_at: Mapped[datetime] = mapped_column(DateTime(timezone=True))  # 家族的绝对有效期。
    revoked_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True))  # 登出或重放造成的撤销。


class RefreshCredential(Base):  # 保留轮换凭证摘要以检测重放。
    __tablename__ = "refresh_tokens"  # 持久化刷新记录表。
    __table_args__ = {"schema": "identity"}  # 与会话存放在同一 Schema。
    token_hash: Mapped[bytes] = mapped_column(LargeBinary, primary_key=True)  # 随机令牌的摘要。
    session_id: Mapped[UUID] = mapped_column(ForeignKey("identity.sessions.id", ondelete="CASCADE"))  # 所属登录会话。
    issued_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())  # 本凭证发放时间。
    used_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True))  # 已使用的凭证进入重放检测。
