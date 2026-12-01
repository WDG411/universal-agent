# 各模块通过统一的异常基类声明错误。HTTP 适配器读取状态码、业务码和可展示信息。

from typing import Any  # 引入 Any，供下文使用。


class ApplicationError(Exception):  # 定义 ApplicationError 的数据结构与行为。
    """应用统一业务异常基类：被全局异常处理器捕获并转为标准错误 JSON"""

    status_code: int = 500  # 设置HTTP 状态码并声明其类型。
    code: str = "APPLICATION_ERROR"  # 设置code并声明其类型。
    message: str = "服务器内部错误"  # 设置消息正文并声明其类型。

    # 允许特定调用覆盖默认文案或错误码，通用状态分类继续由异常子类提供。
    def __init__(  # 允许特定调用覆盖默认文案或错误码，通用状态分类继续由异常子类提供。
        self,  # 由 Python 传入当前实例。
        message: str | None = None,  # 传入消息正文。
        *,  # 后续参数只能按名称传入。
        code: str | None = None,  # 接收参数 code，类型由签名约束。
        status_code: int | None = None,  # 传入HTTP 状态码。
        detail: Any = None,  # 接收参数 detail，类型由签名约束。
    ) -> None:  # 使用固定值明确本项参数。
        if message is not None:  # 仅当条件成立时执行：消息正文不指向空值。
            self.message = message  # 设置self.message。
        if code is not None:  # 仅当条件成立时执行：code不指向空值。
            self.code = code  # 设置self.code。
        if status_code is not None:  # 仅当条件成立时执行：HTTP 状态码不指向空值。
            self.status_code = status_code  # 设置self.status_code。
        self.detail = detail  # 设置self.detail。
        super().__init__(self.message)  # 调用 __init__ 处理当前值。


class UnauthorizedError(ApplicationError):  # 定义 UnauthorizedError 的数据结构与行为。
    """401 未认证异常"""

    status_code = 401  # 设置HTTP 状态码。
    code = "UNAUTHORIZED"  # 设置code。
    message = "未登录或登录态已失效"  # 设置消息正文。


class ForbiddenError(ApplicationError):  # 定义 ForbiddenError 的数据结构与行为。
    """403 无权限异常"""

    status_code = 403  # 设置HTTP 状态码。
    code = "FORBIDDEN"  # 设置code。
    message = "无权访问目标资源"  # 设置消息正文。


class NotFoundError(ApplicationError):  # 定义 NotFoundError 的数据结构与行为。
    """404 资源不存在异常"""

    status_code = 404  # 设置HTTP 状态码。
    code = "NOT_FOUND"  # 设置code。
    message = "目标资源不存在"  # 设置消息正文。


class ConflictError(ApplicationError):  # 定义 ConflictError 的数据结构与行为。
    """409 状态冲突异常"""

    status_code = 409  # 设置HTTP 状态码。
    code = "CONFLICT"  # 设置code。
    message = "资源状态冲突"  # 设置消息正文。
