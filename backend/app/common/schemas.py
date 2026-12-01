# 跨路由共享的简短成功响应。
from pydantic import BaseModel  # 定义 Pydantic 数据对象。


class OkResponse(BaseModel):  # 定义 OkResponse 的数据结构与行为。
    """用于删除等无需返回资源内容的操作。"""

    ok: bool = True  # 操作成功时返回统一确认标志。
