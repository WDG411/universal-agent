# 跨路由共享的简短成功响应与统一失败信封。具体数据结构由相应模块声明。

# 导入 Any 标注可选错误详情字段
from typing import Any

# 导入 Pydantic 模型基类
from pydantic import BaseModel


class OkResponse(BaseModel):
    """通用无正文操作成功响应（如删除会话等 POST 接口）"""

    # 固定返回 True 表示操作成功
    ok: bool = True


class ErrorResponse(BaseModel):
    """统一业务错误响应体（与 docs/protocol.md 第 3 节严格对齐）"""

    # 机器可读错误码（如 THREAD_NOT_FOUND / THREAD_INTERRUPTED）
    code: str
    # 面向用户的可读提示信息
    message: str
    # 可选附加调试详情
    detail: Any = None
