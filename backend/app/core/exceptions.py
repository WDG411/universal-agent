# 各模块通过统一的异常基类声明错误。HTTP 适配器读取状态码、业务码和可展示信息。

from typing import Any


class ApplicationError(Exception):
    """应用统一业务异常基类：被全局异常处理器捕获并转为标准错误 JSON"""

    status_code: int = 500
    code: str = "APPLICATION_ERROR"
    message: str = "服务器内部错误"

    # 允许特定调用覆盖默认文案或错误码，通用状态分类继续由异常子类提供。
    def __init__(
        self,
        message: str | None = None,
        *,
        code: str | None = None,
        status_code: int | None = None,
        detail: Any = None,
    ) -> None:
        if message is not None:
            self.message = message
        if code is not None:
            self.code = code
        if status_code is not None:
            self.status_code = status_code
        self.detail = detail
        super().__init__(self.message)


class UnauthorizedError(ApplicationError):
    """401 未认证异常"""

    status_code = 401
    code = "UNAUTHORIZED"
    message = "未登录或登录态已失效"


class ForbiddenError(ApplicationError):
    """403 无权限异常"""

    status_code = 403
    code = "FORBIDDEN"
    message = "无权访问目标资源"


class NotFoundError(ApplicationError):
    """404 资源不存在异常"""

    status_code = 404
    code = "NOT_FOUND"
    message = "目标资源不存在"


class ConflictError(ApplicationError):
    """409 状态冲突异常"""

    status_code = 409
    code = "CONFLICT"
    message = "资源状态冲突"
