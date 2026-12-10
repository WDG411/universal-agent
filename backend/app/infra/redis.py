# Redis 提供可重建的会话缓存、热点业务缓存（RBAC/公告/系统配置/百炼配额/控制台列表）、滑动窗口限流与幂等键支持。

import asyncio
from collections.abc import Awaitable, Callable, Sequence
from hashlib import sha256  # 限流键无需暴露用户名。
import json
import time
from typing import Any, TypeVar
from uuid import UUID, uuid4  # 会话缓存以 sid 定位；滑动窗口成员用随机后缀防碰撞。

from redis.asyncio import Redis  # 异步连接 Redis。
from redis.exceptions import RedisError  # 区分基础设施故障。

from app.core.config import settings  # 读取连接及命名空间配置。
from app.core.exceptions import ApplicationError  # 返回标准限流错误。
from app.core.logging import get_logger  # 记录缓存降级。

logger = get_logger(__name__)  # Redis 基础设施日志。
_client: Redis | None = None  # 每个 API 进程共用一组短超时缓存/限流连接。
_client_loop: asyncio.AbstractEventLoop | None = None  # 绑定事件循环，避免跨 loop 复用已关闭连接池。
_blocking_client: Redis | None = None  # 专供 Pub/Sub 与 XREAD BLOCK 等长阻塞操作，避免被 1s 读超时误杀。
_blocking_client_loop: asyncio.AbstractEventLoop | None = None
_T = TypeVar("_T")

# 基于 ZSET 的原子滑动窗口限流 Lua 脚本：
# 1. 清除窗口外过期记录；2. 统计当前窗口内请求数；3. 超限时直接拒绝且不污染窗口；4. 放行时写入当前毫秒时间戳并续期。
_SLIDING_WINDOW_RATE = (
    "local key = KEYS[1]; "
    "local now_ms = tonumber(ARGV[1]); "
    "local window_ms = tonumber(ARGV[2]); "
    "local limit = tonumber(ARGV[3]); "
    "local member = ARGV[4]; "
    "redis.call('ZREMRANGEBYSCORE', key, '-inf', now_ms - window_ms); "
    "local count = redis.call('ZCARD', key); "
    "if count >= limit then return {0, count} end; "
    "redis.call('ZADD', key, now_ms, member); "
    "redis.call('PEXPIRE', key, window_ms); "
    "return {1, count + 1}"
)

# 业务热点缓存 TTL（秒）；写操作均严格采用写后删缓存（Cache-Aside）保证强一致，TTL 作为兜底上限；Redis 故障时自动回源 PostgreSQL/上游。
RBAC_CACHE_TTL_SECONDS = 86400
ANNOUNCEMENTS_CACHE_TTL_SECONDS = 86400
SYSTEM_SETTING_CACHE_TTL_SECONDS = 86400
CONSOLE_LIST_CACHE_TTL_SECONDS = 86400
CONSOLE_STATIC_CACHE_TTL_SECONDS = 86400
# 外部百炼配额无本地写事件，保持 30 分钟缓存（支持前端强制刷新）。
BAILIAN_QUOTAS_CACHE_TTL_SECONDS = 1800


def get_redis() -> Redis:  # 在当前应用事件循环惰性建立短超时连接池。
    global _client, _client_loop  # 当前进程共享客户端。
    try:
        running_loop = asyncio.get_running_loop()
    except RuntimeError:
        running_loop = None
    if _client is None or (_client_loop is not None and running_loop is not None and _client_loop is not running_loop):
        _client = Redis.from_url(  # 基础设施故障时保持等待有界。
            settings.redis.url, decode_responses=True, socket_connect_timeout=1, socket_timeout=1,  # 返回字符串。
        )  # 完成客户端配置。
        _client_loop = running_loop
    return _client  # 返回可复用客户端。


def get_blocking_redis() -> Redis:
    """返回供 Pub/Sub 与 XREAD BLOCK 等长阻塞操作专用的 Redis 连接池（无读超时限制）。"""
    global _blocking_client, _blocking_client_loop
    try:
        running_loop = asyncio.get_running_loop()
    except RuntimeError:
        running_loop = None
    if _blocking_client is None or (
        _blocking_client_loop is not None
        and running_loop is not None
        and _blocking_client_loop is not running_loop
    ):
        _blocking_client = Redis.from_url(
            settings.redis.url,
            decode_responses=True,
            socket_connect_timeout=1,
            socket_timeout=None,
            socket_keepalive=True,
            health_check_interval=30,
        )
        _blocking_client_loop = running_loop
    return _blocking_client


def cache_key(*parts: object) -> str:
    """构造带环境前缀的统一 Redis 缓存键。"""
    return ":".join((settings.redis.key_prefix, *(str(part) for part in parts)))


def rbac_user_roles_key(user_id: int) -> str:
    return cache_key("rbac", "user_roles", user_id)


def rbac_role_perms_key(role_code: str) -> str:
    return cache_key("rbac", "role_perms", role_code)


def active_announcements_key() -> str:
    return cache_key("sys", "announcements", "active")


def system_setting_key(key: str) -> str:
    return cache_key("sys", "setting", key)


def bailian_quotas_key(platform_id: UUID) -> str:
    return cache_key("bailian", "quotas", platform_id)


def console_mail_accounts_key() -> str:
    return cache_key("console", "mail_accounts")


def console_roles_key() -> str:
    return cache_key("console", "roles")


def console_permissions_key() -> str:
    return cache_key("console", "permissions")


def console_apis_key() -> str:
    return cache_key("console", "apis")


def console_announcements_key() -> str:
    return cache_key("console", "announcements", "all")


def idempotency_cache_key(scope: str, actor_id: object, raw_key: str) -> str:
    digest = sha256(raw_key.encode()).hexdigest()
    return cache_key("idempotency", scope, actor_id, digest)


async def cache_get_json(key: str) -> Any | None:
    """读取 JSON 缓存；未命中、反序列化失败或 Redis 异常时均降级返回 None。"""
    try:
        raw = await get_redis().get(key)
    except RedisError:
        logger.debug("Redis 缓存读取降级", cache_key=key)
        return None
    if raw is None:
        return None
    try:
        return json.loads(raw)
    except (ValueError, TypeError):
        return None


async def cache_mget_json(keys: Sequence[str]) -> list[Any | None]:
    """批量读取 JSON 缓存；Redis 异常时整批降级为未命中。"""
    if not keys:
        return []
    try:
        raw_values = await get_redis().mget(list(keys))
    except RedisError:
        logger.debug("Redis 批量缓存读取降级", key_count=len(keys))
        return [None] * len(keys)
    results: list[Any | None] = []
    for raw in raw_values:
        if raw is None:
            results.append(None)
            continue
        try:
            results.append(json.loads(raw))
        except (ValueError, TypeError):
            results.append(None)
    return results


async def cache_set_json(key: str, value: Any, *, ttl_seconds: int) -> None:
    """写入 JSON 缓存并设置过期时间；Redis 异常时静默降级。"""
    try:
        payload = json.dumps(value, ensure_ascii=False)
        await get_redis().set(key, payload, ex=ttl_seconds)
    except (RedisError, TypeError, ValueError):
        logger.debug("Redis 缓存写入降级", cache_key=key)


async def cache_get_or_load_list(
    key: str,
    *,
    ttl_seconds: int,
    loader: Callable[[], Awaitable[list[_T]]],
    deserialize: Callable[[Any], _T],
    serialize: Callable[[_T], Any],
) -> list[_T]:
    """统一的列表类读穿缓存：优先命中并反序列化，结构不匹配或 Redis 异常时记录日志并自动回源。"""
    cached = await cache_get_json(key)
    if isinstance(cached, list):
        try:
            return [deserialize(entry) for entry in cached]
        except Exception:
            logger.debug("Redis 列表缓存反序列化降级，回源查询", cache_key=key)
    items = await loader()
    await cache_set_json(key, [serialize(item) for item in items], ttl_seconds=ttl_seconds)
    return items


async def cache_delete(*keys: str) -> None:
    """删除一个或多个缓存键；Redis 异常时静默降级。"""
    valid_keys = [k for k in keys if k]
    if not valid_keys:
        return
    try:
        await get_redis().delete(*valid_keys)
    except RedisError:
        logger.debug("Redis 缓存失效降级", key_count=len(valid_keys))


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


async def cache_sessions_revoked(sids: Sequence[UUID]) -> None:
    """使用单次 Redis 管道批量写入会话撤销标记，避免循环逐条网络往返。"""
    if not sids:
        return
    ttl = settings.jwt.expire_minutes * 60
    try:
        pipe = get_redis().pipeline()
        for sid in sids:
            pipe.set(_session_key(sid), "revoked", ex=ttl)
        await pipe.execute()
    except RedisError:
        logger.debug("Redis 批量会话撤销缓存写入降级", session_count=len(sids))


async def enforce_rate_limit(
    scope: str, subject: str, limit: int, *, window_seconds: int = 60,
) -> None:
    """基于 Redis ZSET 的原子滑动窗口限流，消除固定窗口跨分钟边界突发问题。"""
    digest = sha256(subject.encode()).hexdigest()  # 主体做摘要，限制键空间长度。
    key = f"{settings.redis.key_prefix}:limit:sw:{scope}:{digest}"  # 每个操作独享滑动窗口。
    now_ms = int(time.time() * 1000)
    window_ms = max(1, window_seconds) * 1000
    member = f"{now_ms}:{uuid4().hex[:12]}"
    try:  # Redis 任一节点的连接异常应被映射为业务错误。
        result = await get_redis().eval(
            _SLIDING_WINDOW_RATE, 1, key, str(now_ms), str(window_ms), str(limit), member,
        )
    except RedisError as exc:  # 保证限流故障时昂贵操作不会无限量放行。
        raise ApplicationError("请求保护服务暂不可用", code="RATE_LIMIT_UNAVAILABLE", status_code=503) from exc  # 客户端可稍后重试。
    allowed = int(result[0]) if isinstance(result, (list, tuple)) and result else int(result <= limit)
    if not allowed:  # 超过滑动窗口额度。
        raise ApplicationError("请求过于频繁，请稍后重试", code="RATE_LIMITED", status_code=429)  # 停止进入密码校验或模型运行。


async def close_redis() -> None:  # 清理当前 API 进程的 Redis 连接。
    global _client, _blocking_client  # 下次 API 生命周期重新创建连接池。
    client, _client = _client, None  # 先清理复用入口。
    blocking_client, _blocking_client = _blocking_client, None
    if client is not None:  # 已处理的请求可能没有用到 Redis。
        await client.aclose()  # 异步关闭连接池。
    if blocking_client is not None:
        await blocking_client.aclose()
