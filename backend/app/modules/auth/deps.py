# 请求依赖验证 Bearer Token、解码用户 ID 并检查当前账号。流式入口的鉴权会释放短事务。

from fastapi import Depends  # 让框架注入鉴权、数据库或资源依赖。
from fastapi.security import HTTPAuthorizationCredentials, HTTPBearer  # 引入供本文件共用的 HTTPAuthorizationCredentials、HTTPBearer。
from sqlalchemy.ext.asyncio import AsyncSession  # 为异步数据库会话标注类型。

from app.core.exceptions import UnauthorizedError  # 引入 UnauthorizedError，供下文使用。
from app.core.logging import get_logger  # 获取结构化日志器。
from app.core.security import decode_access_token  # 引入 decode_access_token，供下文使用。
from app.infra.database import get_session  # 取得请求级数据库会话。

from .models import User  # 引入 User，供下文使用。
from .repository import AuthRepository  # 引入 AuthRepository，供下文使用。

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。

_bearer_scheme = HTTPBearer(auto_error=False)  # 创建 HTTPBearer 实例，结果存入_bearer_scheme。


# 适合普通 HTTP 路由，返回已核验的用户实体。
async def get_current_user(  # 适合普通 HTTP 路由，返回已核验的用户实体。
    credentials: HTTPAuthorizationCredentials | None = Depends(_bearer_scheme),  # 接收参数 credentials，类型由签名约束。
    session: AsyncSession = Depends(get_session),  # 传入异步数据库会话。
) -> User:  # 使用User作为当前表达式的输入。
    """FastAPI 公共鉴权依赖：校验 JWT 并返回当前活跃 User 实体"""
    if credentials is None or credentials.scheme.lower() != "bearer":  # 仅当条件成立时执行：credentials指向空值或lower 的结果不同于「bearer」。
        raise UnauthorizedError("缺少认证令牌")  # 抛出创建 UnauthorizedError 实例，交由上层处理。

    payload = decode_access_token(credentials.credentials)  # decode_access_token 的结果，结果存入结构化载荷。
    try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
        user_id = int(payload["sub"])  # 转换为整数，结果存入账户 ID。
    except (TypeError, ValueError) as exc:  # 捕获有序元组并进入恢复或响应处理。
        raise UnauthorizedError("令牌用户标识格式错误", code="INVALID_TOKEN") from exc  # 抛出创建 UnauthorizedError 实例，交由上层处理。

    user = await AuthRepository(session).get_by_id(user_id)  # 等待读取 by_id，结果存入user。
    if user is None or user.status != "active":  # 仅当条件成立时执行：user指向空值或当前状态不同于「active」。
        logger.warning("鉴权被拒：用户不存在或已禁用", user_id=user_id)  # 记录需要排查的情况。
        raise UnauthorizedError("用户不存在或已禁用")  # 抛出创建 UnauthorizedError 实例，交由上层处理。
    return user  # 返回user。


# 开流前读取并校验账号，只保留用户 ID，不将 SQLAlchemy 会话带入 SSE 生命周期。
async def get_stream_user_id(  # 开流前读取并校验账号，只保留用户 ID，不将 SQLAlchemy 会话带入 SSE 生命周期。
    credentials: HTTPAuthorizationCredentials | None = Depends(_bearer_scheme),  # 接收参数 credentials，类型由签名约束。
    session: AsyncSession = Depends(get_session, scope="function"),  # 为调用传入 scope。
) -> int:  # 使用int作为当前表达式的输入。
    """长连接鉴权完成后及时归还数据库连接。"""
    user = await get_current_user(credentials, session)  # 等待读取 current_user，结果存入user。
    return user.id  # 返回user的 id。
