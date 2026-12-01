# 会话元数据命令的校验及响应。历史和 SSE 使用执行模块的独立协议类型。

from datetime import datetime
from typing import Annotated
from uuid import UUID

from pydantic import BaseModel, ConfigDict, StringConstraints

TrimmedTitle = Annotated[str, StringConstraints(strip_whitespace=True, min_length=1, max_length=200)]


class CreateThreadRequest(BaseModel):
    """新建会话请求体"""

    title: TrimmedTitle | None = None


class RenameThreadRequest(BaseModel):
    """重命名会话请求体"""

    thread_id: UUID
    title: TrimmedTitle


class DeleteThreadRequest(BaseModel):
    """删除会话请求体"""

    thread_id: UUID


class ChatThreadItem(BaseModel):
    """会话列表单项视图"""

    model_config = ConfigDict(from_attributes=True)

    thread_id: UUID
    title: str
    created_at: datetime
    updated_at: datetime
