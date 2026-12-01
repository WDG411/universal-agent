# 账户表持久化用户名、密码哈希和账号状态。对外响应由安全视图筛选字段。

# 导入 SQLAlchemy 大整型主键与字符串列类型
from sqlalchemy import BigInteger, Boolean, Identity, String  # 引入供本文件共用的 BigInteger、Boolean、Identity、String。
# 导入 ORM 强类型字段标注与列定义函数
from sqlalchemy.orm import Mapped, mapped_column  # 映射 ORM 字段与数据库列。

# 导入业务表基类（归属 biz Schema）与时间戳混入类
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
