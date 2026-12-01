# 统一维护密码哈希、密码校验和 JWT。认证服务在工作线程运行耗资源的哈希操作。

from datetime import datetime, timedelta, timezone  # 读取或表示带时间信息的业务值。
from uuid import UUID, uuid4  # 为会话和每个访问凭证使用独立标识。
from typing import Any  # 引入 Any，供下文使用。

import jwt  # 引入 jwt，供下文使用。
from pwdlib import PasswordHash  # 引入 PasswordHash，供下文使用。

from app.core.config import settings  # 引入 settings，供下文使用。
from app.core.exceptions import UnauthorizedError  # 引入 UnauthorizedError，供下文使用。

_password_hasher = PasswordHash.recommended()  # recommended 的结果，结果存入_password_hasher。

# 隔离新账号库签发的令牌，防止旧令牌绑定到新库中复用的数字账号 ID。
_TOKEN_ISSUER = "agent-react.identity.v2"  # 设置_TOKEN_ISSUER。


# 将用户密码转成可持久化的 Argon2 哈希。
def hash_password(plain_password: str) -> str:  # 将用户密码转成可持久化的 Argon2 哈希。
    """将明文密码做不可逆 Argon2 加盐哈希"""
    return _password_hasher.hash(plain_password)  # 返回hash 的结果。


# 使用现有哈希检查凭证，不要求业务层了解算法细节。
def verify_password(plain_password: str, password_hash: str) -> bool:  # 使用现有哈希检查凭证，不要求业务层了解算法细节。
    """使用常量时间比对校验密码哈希"""
    return _password_hasher.verify(plain_password, password_hash)  # 返回verify 的结果。


# 写入用户标识与有效期并签名，客户端只携带签发的访问令牌。
def create_access_token(user_id: int, username: str, sid: UUID) -> str:  # 写入用户标识与有效期并签名，客户端只携带签发的访问令牌。
    """为已认证用户签发 JWT Access Token"""
    now = datetime.now(timezone.utc)  # now 的结果，结果存入now。
    expire = now + timedelta(minutes=settings.jwt.expire_minutes)  # 设置expire。
    payload: dict[str, Any] = {  # 设置结构化载荷并声明其类型。
        "iss": _TOKEN_ISSUER,  # 将iss加入当前映射。
        "sub": str(user_id),  # 将sub加入当前映射。
        "jti": uuid4().hex,  # 同一秒内换发的访问凭证也有不同身份。
        "sid": str(sid),  # 将 JWT 绑定到服务端会话。
        "username": username,  # 将username加入当前映射。
        "iat": int(now.timestamp()),  # 将iat加入当前映射。
        "exp": int(expire.timestamp()),  # 将exp加入当前映射。
    }  # 结束当前键值映射。
    return jwt.encode(  # 返回encode 的结果。
        payload,  # 为返回值组装当前分项。
        settings.jwt.secret_key,  # 为返回值组装当前分项。
        algorithm=settings.jwt.algorithm,  # 为调用传入 algorithm。
    )  # 结束 jwt.encode 的参数列表。


# 校验签名与过期时间后允许鉴权依赖读取用户标识。
def decode_access_token(token: str) -> dict[str, Any]:  # 校验签名与过期时间后允许鉴权依赖读取用户标识。
    """解析并校验 JWT Token，失败时统一抛出 401 UnauthorizedError"""
    try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
        payload = jwt.decode(  # decode 的结果，结果存入结构化载荷。
            token,  # 使用token作为当前表达式的输入。
            settings.jwt.secret_key,  # 使用应用配置作为当前表达式的输入。
            algorithms=[settings.jwt.algorithm],  # 为调用传入 algorithms。
            options={"require": ["exp", "iat", "sub", "sid"]},  # 强制提供有效期和关联标识。
            issuer=_TOKEN_ISSUER,  # 为调用传入 issuer。
        )  # 结束 jwt.decode 的参数列表。
    except jwt.ExpiredSignatureError as exc:  # 捕获jwt的 ExpiredSignatureError并进入恢复或响应处理。
        raise UnauthorizedError("登录已过期，请重新登录", code="TOKEN_EXPIRED") from exc  # 抛出创建 UnauthorizedError 实例，交由上层处理。
    except jwt.InvalidTokenError as exc:  # 捕获jwt的 InvalidTokenError并进入恢复或响应处理。
        raise UnauthorizedError("无效的访问令牌", code="INVALID_TOKEN") from exc  # 抛出创建 UnauthorizedError 实例，交由上层处理。

    if not payload.get("sub"):  # 仅当条件成立时执行：未满足查找指定键并允许按默认值处理缺失。
        raise UnauthorizedError("访问令牌缺少用户标识", code="INVALID_TOKEN")  # 抛出创建 UnauthorizedError 实例，交由上层处理。
    return payload  # 返回结构化载荷。
