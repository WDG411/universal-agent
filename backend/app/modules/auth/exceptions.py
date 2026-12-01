# 定义凭证无效和用户名重复的稳定错误码。登录错误文案对账号状态保持一致。

# 导入全局 409 冲突异常与 401 未认证异常基类
from app.core.exceptions import ConflictError, UnauthorizedError


class UsernameAlreadyExistsError(ConflictError):
    """注册时用户名已存在（HTTP 409）"""

    # 机器可读业务错误码
    code = "USERNAME_ALREADY_EXISTS"
    # 面向前端展示的中文提示
    message = "用户名已被注册"


class InvalidCredentialsError(UnauthorizedError):
    """登录时用户名不存在或密码不匹配（HTTP 401）"""

    # 机器可读业务错误码（不区分“用户不存在”还是“密码错”，避免账号枚举）
    code = "INVALID_CREDENTIALS"
    # 面向前端展示的中文提示
    message = "用户名或密码错误"
