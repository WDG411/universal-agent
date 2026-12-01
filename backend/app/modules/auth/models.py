# 账户表持久化用户名、密码哈希和账号状态。对外响应由安全视图筛选字段。

# 导入 SQLAlchemy 大整型主键与字符串列类型
from sqlalchemy import BigInteger, String
# 导入 ORM 强类型字段标注与列定义函数
from sqlalchemy.orm import Mapped, mapped_column

# 导入业务表基类（归属 biz Schema）与时间戳混入类
from app.common.models import Base, TimestampMixin


class User(TimestampMixin, Base):
    """用户账户表 ORM 模型（映射 biz.users）"""

    # 指定表名为 users，结合 Base.metadata 自动落在 biz.users
    __tablename__ = "users"

    # 自增主键 ID
    id: Mapped[int] = mapped_column(BigInteger, primary_key=True, autoincrement=True)
    # 唯一登录用户名，最长 80 字符
    username: Mapped[str] = mapped_column(String(80), unique=True, nullable=False)
    # Argon2 加密后的密码哈希（绝不存储明文密码）
    password_hash: Mapped[str] = mapped_column(String(255), nullable=False)
    # 账户状态（active / disabled），默认启用
    status: Mapped[str] = mapped_column(String(30), nullable=False, default="active")
