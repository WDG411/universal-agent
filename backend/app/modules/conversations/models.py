# 业务会话表记录所有者、标题及最后活跃时间。会话 UUID 同时供运行引擎定位原有检查点。

# 导入 uuid 生成全局唯一会话 ID
import uuid  # 引入 uuid，供下文使用。

# 导入 SQLAlchemy 大整型、外键与字符串列类型
from sqlalchemy import BigInteger, ForeignKey, String  # 引入供本文件共用的 BigInteger、ForeignKey、String。
# 导入 PostgreSQL 原生 UUID 列类型
from sqlalchemy.dialects.postgresql import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。
# 导入 ORM 强类型字段标注与列定义
from sqlalchemy.orm import Mapped, mapped_column  # 映射 ORM 字段与数据库列。

# 导入业务表基类（归属 biz Schema）与时间戳混入类
from app.common.models import Base, TimestampMixin  # 引入供本文件共用的 Base、TimestampMixin。


class ChatThread(TimestampMixin, Base):  # 定义 ChatThread 的数据结构与行为。
    """会话元数据表 ORM 模型。"""

    __tablename__ = "threads"  # 设置__tablename__。
    __table_args__ = {"schema": "conversation"}  # 设置__table_args__。

    # 会话主键 UUID，同时作为 LangGraph Checkpointer 的 thread_id
    id: Mapped[uuid.UUID] = mapped_column(  # 为id映射 ORM 字段与数据库列。
        UUID(as_uuid=True),  # 为调用传入 as_uuid。
        primary_key=True,  # 声明此字段是否构成主键。
        default=uuid.uuid4,  # 提供字段的默认值。
    )  # 结束 mapped_column 的参数列表。
    # 会话通过跨 Schema 外键引用账号，账号删除时级联删除会话。
    user_id: Mapped[int] = mapped_column(  # 为账户 ID映射 ORM 字段与数据库列。
        BigInteger,  # 使用BigInteger作为当前表达式的输入。
        ForeignKey("identity.users.id", ondelete="CASCADE"),  # 为调用传入 ondelete。
        nullable=False,  # 声明数据库列能否为空。
    )  # 结束 mapped_column 的参数列表。
    # 侧边栏展示的会话标题，默认“新会话”
    title: Mapped[str] = mapped_column(String(200), nullable=False, default="新会话")  # 为展示标题映射 ORM 字段与数据库列。
    # 标题来源状态：default（未命名默认） / auto（AI 已自动命名） / user（用户显式指定或重命名）
    title_source: Mapped[str] = mapped_column(String(20), nullable=False, default="default")  # 为title_source映射 ORM 字段与数据库列。
