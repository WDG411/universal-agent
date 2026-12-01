# 同一个错误覆盖会话不存在与当前用户不可访问两类情况，避免暴露其他用户的会话状态。

# 导入全局 404 异常基类
from app.core.exceptions import NotFoundError


class ChatThreadNotFoundError(NotFoundError):
    """会话不存在或不属于当前登录用户（统一返回 404，避免暴露他人会话存在性）"""

    # 机器可读业务错误码
    code = "THREAD_NOT_FOUND"
    # 面向前端展示的中文提示
    message = "会话不存在或无权访问"
