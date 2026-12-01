# SQLAlchemy 模型按业务域显式声明 Schema。通用时间列使用带时区的时间戳。

# 导入 datetime 类型注解
from datetime import datetime  # 读取或表示带时间信息的业务值。

# 导入 SQLAlchemy 时间列、元数据与数据库函数（如 NOW()）
from sqlalchemy import DateTime, func  # 引入供本文件共用的 DateTime、func。
# 导入 ORM 声明基类与强类型列映射工具
from sqlalchemy.orm import DeclarativeBase, Mapped, mapped_column  # 映射 ORM 字段与数据库列。

class Base(DeclarativeBase):  # 定义 Base 的数据结构与行为。
    """业务 ORM 的公共基类。模型自行声明所属 Schema。"""


class TimestampMixin:  # 定义 TimestampMixin 的数据结构与行为。
    """通用时间戳混入类：为业务表自动提供带时区的 created_at / updated_at 字段"""

    # 记录创建时间：由数据库服务端 CURRENT_TIMESTAMP / NOW() 自动填充
    created_at: Mapped[datetime] = mapped_column(  # 为created_at映射 ORM 字段与数据库列。
        DateTime(timezone=True),  # 为调用传入 timezone。
        nullable=False,  # 声明数据库列能否为空。
        server_default=func.now(),  # 由数据库在插入时填充缺省值。
    )  # 结束 mapped_column 的参数列表。
    # 记录最后更新时间：插入时默认当前时间，ORM 更新时自动刷新
    updated_at: Mapped[datetime] = mapped_column(  # 为updated_at映射 ORM 字段与数据库列。
        DateTime(timezone=True),  # 为调用传入 timezone。
        nullable=False,  # 声明数据库列能否为空。
        server_default=func.now(),  # 由数据库在插入时填充缺省值。
        onupdate=func.now(),  # 为调用传入 onupdate。
    )  # 结束 mapped_column 的参数列表。
