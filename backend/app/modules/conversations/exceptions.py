# 同一个错误覆盖会话不存在与当前用户不可访问两类情况，避免暴露其他用户的会话状态。

# 导入全局 404 异常基类
from app.core.exceptions import NotFoundError  # 引入 NotFoundError，供下文使用。


class ChatThreadNotFoundError(NotFoundError):  # 定义 ChatThreadNotFoundError 的数据结构与行为。
    """会话不存在或不属于当前登录用户（统一返回 404，避免暴露他人会话存在性）"""

    # 机器可读业务错误码
    code = "THREAD_NOT_FOUND"  # 设置code。
    # 面向前端展示的中文提示
    message = "会话不存在或无权访问"  # 设置消息正文。
