# 会话元数据命令的校验及响应。历史和 SSE 使用执行模块的独立协议类型。

from datetime import datetime  # 读取或表示带时间信息的业务值。
from typing import Annotated  # 引入 Annotated，供下文使用。
from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from pydantic import BaseModel, ConfigDict, StringConstraints  # 定义 Pydantic 数据对象。

TrimmedTitle = Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=200)]  # 设置TrimmedTitle。


class CreateThreadRequest(BaseModel):  # 定义 CreateThreadRequest 的数据结构与行为。
    """新建会话请求体"""

    title: TrimmedTitle | None = None  # 设置展示标题并声明其类型。


class RenameThreadRequest(BaseModel):  # 定义 RenameThreadRequest 的数据结构与行为。
    """重命名会话请求体"""

    thread_id: UUID  # 声明会话 ID的类型约束。
    title: TrimmedTitle  # 声明展示标题的类型约束。


class PinThreadRequest(BaseModel):
    """置顶或取消置顶会话请求体"""

    thread_id: UUID
    pinned: bool


class DeleteThreadRequest(BaseModel):  # 定义 DeleteThreadRequest 的数据结构与行为。
    """删除会话请求体"""

    thread_id: UUID  # 声明会话 ID的类型约束。


class ChatThreadItem(BaseModel):  # 定义 ChatThreadItem 的数据结构与行为。
    """会话列表单项视图"""

    model_config = ConfigDict(from_attributes=True)  # 创建 ConfigDict 实例，结果存入Pydantic 的模型行为配置。

    thread_id: UUID  # 声明会话 ID的类型约束。
    title: str  # 声明展示标题的类型约束。
    is_pinned: bool = False
    pinned_at: datetime | None = None
    created_at: datetime  # 声明created_at的类型约束。
    updated_at: datetime  # 声明updated_at的类型约束。
