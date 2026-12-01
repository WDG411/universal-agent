# SQLAlchemy 模型共同使用业务 Schema 和数据库生成的时区时间戳。每个模块定义各自拥有的数据表。

# 导入 datetime 类型注解
from datetime import datetime

# 导入 SQLAlchemy 时间列、元数据与数据库函数（如 NOW()）
from sqlalchemy import DateTime, MetaData, func
# 导入 ORM 声明基类与强类型列映射工具
from sqlalchemy.orm import DeclarativeBase, Mapped, mapped_column

# 导入全局配置以读取业务 Schema 名称（默认 biz）
from app.core.config import settings


class Base(DeclarativeBase):
    """业务表 ORM 统一基类：所有继承该基类的表默认归属 biz Schema"""

    # 显式绑定 MetaData(schema="biz")，使 ORM 读写和外键引用全部精准落在 biz Schema 下
    metadata = MetaData(schema=settings.db.biz_schema)


class TimestampMixin:
    """通用时间戳混入类：为业务表自动提供带时区的 created_at / updated_at 字段"""

    # 记录创建时间：由数据库服务端 CURRENT_TIMESTAMP / NOW() 自动填充
    created_at: Mapped[datetime] = mapped_column(
        DateTime(timezone=True),
        nullable=False,
        server_default=func.now(),
    )
    # 记录最后更新时间：插入时默认当前时间，ORM 更新时自动刷新
    updated_at: Mapped[datetime] = mapped_column(
        DateTime(timezone=True),
        nullable=False,
        server_default=func.now(),
        onupdate=func.now(),
    )
