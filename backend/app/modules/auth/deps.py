# 在短事务中校验 JWT、登录会话和账户，SSE 只持有已验证的身份字段。

from uuid import UUID  # 校验 JWT 中的随机会话标识。

from fastapi import Depends  # 注入 Bearer 凭证和数据库会话。
from fastapi.security import HTTPAuthorizationCredentials, HTTPBearer  # 解析 Authorization 头。
from sqlalchemy.ext.asyncio import AsyncSession  # 声明鉴权所需业务连接类型。

from app.core.exceptions import UnauthorizedError  # 统一认证失败响应。
from app.core.security import decode_access_token  # 验证签名、有效期和签发者。
from app.infra.database import get_session  # 在请求或开流前建立短连接。

from .models import User  # 当前已授权账户。
from .sessions import AccessIdentity, authorized_user  # 同时校验账号和 sid。

_bearer = HTTPBearer(auto_error=False)  # 空令牌由项目的异常处理器统一返回 401。


def _decode(credentials: HTTPAuthorizationCredentials | None) -> AccessIdentity:  # 将公开 JWT 投影为服务端身份。
    if credentials is None or credentials.scheme.lower() != "bearer":  # 只接受 Bearer 访问凭证。
        raise UnauthorizedError("缺少认证令牌")  # 标准鉴权失败。
    payload = decode_access_token(credentials.credentials)  # 先核验签名和时限。
    try:  # 拒绝字段格式错误的已签名令牌。
        return AccessIdentity(int(payload["sub"]), UUID(payload["sid"]))  # 核对身份和会话字段类型。
    except (ValueError, TypeError, KeyError, AttributeError) as exc:  # UUID 和整数解析均可能失败。
        raise UnauthorizedError("访问令牌标识无效", code="INVALID_TOKEN") from exc  # 发布统一错误码。


async def _verify(session: AsyncSession, identity: AccessIdentity) -> User:  # 复用普通与流式鉴权语义。
    user = await authorized_user(session, identity)  # 联合核对当前账户与持久会话。
    if user is None:  # Redis 或数据库已发现撤销、禁用或到期。
        raise UnauthorizedError("会话已失效，请重新登录", code="SESSION_REVOKED")  # 当前 JWT 不能继续访问。
    return user  # 供业务路由使用已授权账户。


async def get_current_user(  # 给普通 API 提供账户。
    credentials: HTTPAuthorizationCredentials | None = Depends(_bearer),  # 公开访问凭证。
    session: AsyncSession = Depends(get_session),  # 随 HTTP 请求释放的连接。
) -> User:  # 已验证的账户对象。
    return await _verify(session, _decode(credentials))  # 验证 JWT 与持久会话。


async def get_stream_identity(  # 给长连接提供用户与登录会话身份。
    credentials: HTTPAuthorizationCredentials | None = Depends(_bearer),  # 首次建立连接时验证。
    session: AsyncSession = Depends(get_session, scope="function"),  # 发送响应头前归还数据库连接。
) -> AccessIdentity:  # 退出鉴权依赖后仅保留基本身份。
    identity = _decode(credentials)  # 提取用户和会话。
    await _verify(session, identity)  # 与普通接口使用同一撤销判定。
    return identity  # 供运行期间监听 sid 撤销。


async def get_stream_user_id(identity: AccessIdentity = Depends(get_stream_identity)) -> int:  # 为只需要短连接用户归属的命令提供 ID。
    return identity.user_id  # 业务删除等操作无需持有登录状态对象。
