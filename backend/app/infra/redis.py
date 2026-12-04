# Redis 提供可重建的会话缓存与跨进程的登录、对话限流。

from hashlib import sha256  # 限流键无需暴露用户名。
from uuid import UUID  # 会话缓存以 sid 定位。

from redis.asyncio import Redis  # 异步连接 Redis。
from redis.exceptions import RedisError  # 区分基础设施故障。

from app.core.config import settings  # 读取连接及命名空间配置。
from app.core.exceptions import ApplicationError  # 返回标准限流错误。
from app.core.logging import get_logger  # 记录缓存降级。

logger = get_logger(__name__)  # Redis 基础设施日志。
_client: Redis | None = None  # 每个 API 进程共用一组连接。
_RATE = (  # 原子计算额度并为新窗口设置过期。
    "local n = redis.call('INCR', KEYS[1]); "  # 递增次数。
    "if n == 1 then redis.call('EXPIRE', KEYS[1], 60) end; "  # 仅首次设置一分钟窗口。
    "return n"  # 返回窗口内的请求数。
)  # 结束 Lua 脚本。


def get_redis() -> Redis:  # 在当前应用事件循环惰性建立连接池。
    global _client  # 当前进程共享客户端。
    if _client is None:  # 上一个应用生命周期可能已经关闭连接。
        _client = Redis.from_url(  # 基础设施故障时保持等待有界。
            settings.redis.url, decode_responses=True, socket_connect_timeout=1, socket_timeout=1,  # 返回字符串。
        )  # 完成客户端配置。
    return _client  # 返回可复用客户端。


def _session_key(sid: UUID) -> str:  # 定位一个完整登录会话的缓存项。
    return f"{settings.redis.key_prefix}:session:{sid}"  # 按环境隔离会话快照。


async def session_cache(sid: UUID) -> str | None:  # 缓存只能加速授权判断。
    try:  # Redis 重启或键过期都可回源。
        return await get_redis().get(_session_key(sid))  # 读取 active、revoked 或空。
    except RedisError:  # PostgreSQL 仍提供权威记录。
        return None  # 按缓存未命中处理。


async def cache_session(sid: UUID, *, revoked: bool) -> None:  # 回填会话或覆盖为已撤销。
    try:  # 有效态回填不得覆盖并发写入的撤销标记。
        await get_redis().set(  # 状态和有效期一次写入。
            _session_key(sid), "revoked" if revoked else "active",  # 记录会话状态。
            ex=settings.jwt.expire_minutes * 60 if revoked else 30, nx=not revoked,  # 撤销覆盖最长 JWT 生命周期。
        )  # 完成缓存写入。
    except RedisError:  # 已提交的数据库授权状态继续生效。
        logger.debug("Redis 会话缓存写入降级", session_id=str(sid))  # 日志不包含令牌。


async def enforce_rate_limit(scope: str, subject: str, limit: int) -> None:  # 检查共享的一分钟配额。
    digest = sha256(subject.encode()).hexdigest()  # 主体做摘要，限制键空间长度。
    key = f"{settings.redis.key_prefix}:limit:{scope}:{digest}"  # 每个操作独享额度。
    try:  # Redis 任一节点的连接异常应被映射为业务错误。
        count = await get_redis().eval(_RATE, 1, key)  # 原子获取计数。
    except RedisError as exc:  # 保证限流故障时昂贵操作不会无限量放行。
        raise ApplicationError("请求保护服务暂不可用", code="RATE_LIMIT_UNAVAILABLE", status_code=503) from exc  # 客户端可稍后重试。
    if count > limit:  # 超过当前窗口额度。
        raise ApplicationError("请求过于频繁，请稍后重试", code="RATE_LIMITED", status_code=429)  # 停止进入密码校验或模型运行。


async def closeget_redis() -> None:  # 清理当前 API 进程的 Redis 连接。
    global _client  # 下次 API 生命周期重新创建连接池。
    client, _client = _client, None  # 先清理复用入口。
    if client is not None:  # 已处理的请求可能没有用到 Redis。
        await client.aclose()  # 异步关闭连接池。
