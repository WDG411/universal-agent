# 系统运行指标采集与持久化引擎：Redis 负责高频实时计数与 HyperLogLog 日活，PostgreSQL system.daily_metrics 负责长期日维度落盘。

from dataclasses import dataclass
from datetime import date, datetime, timedelta, timezone
import time
from typing import Literal

from redis.exceptions import RedisError
from sqlalchemy.dialects.postgresql import insert as pg_insert
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.logging import get_logger
from app.infra.database import open_session
from app.infra.redis import cache_key, get_redis
from app.infra.system_models import SystemDailyMetric

logger = get_logger(__name__)

MetricField = Literal[
    "new_users",
    "chat_runs",
    "chat_runs_completed",
    "chat_runs_failed",
    "documents_uploaded",
    "mail_sent",
    "mail_failed",
    "api_requests",
]

DAILY_COUNTER_FIELDS: tuple[MetricField, ...] = (
    "new_users",
    "chat_runs",
    "chat_runs_completed",
    "chat_runs_failed",
    "documents_uploaded",
    "mail_sent",
    "mail_failed",
    "api_requests",
)

DAILY_REDIS_TTL_SECONDS = 8 * 24 * 3600  # 保留 8 天，覆盖定时落盘与跨日补偿窗口
ONLINE_WINDOW_SECONDS = 300  # 5 分钟内有请求的账号视为实时在线
ANALYTICS_OVERVIEW_CACHE_TTL_SECONDS = 30


@dataclass(frozen=True, slots=True)
class RealtimeSnapshot:
    online_users_5m: int
    today_dau: int
    today_counters: dict[str, int]
    redis_connected: bool


def _today_utc() -> date:
    return datetime.now(timezone.utc).date()


def dau_hll_key(day: date) -> str:
    return cache_key("analytics", "dau", day.isoformat())


def daily_hash_key(day: date) -> str:
    return cache_key("analytics", "daily", day.isoformat())


def online_zset_key() -> str:
    return cache_key("analytics", "online")


def analytics_overview_cache_key(days: int) -> str:
    return cache_key("analytics", "overview", days)


async def record_user_activity(user_id: int) -> None:
    """记录用户实时在线状态、当日 DAU（HyperLogLog）及 API 请求数；Redis 异常静默降级。"""
    day = _today_utc()
    now_ts = int(time.time())
    try:
        pipe = get_redis().pipeline(transaction=False)
        pipe.pfadd(dau_hll_key(day), str(user_id))
        pipe.expire(dau_hll_key(day), DAILY_REDIS_TTL_SECONDS)
        pipe.zadd(online_zset_key(), {str(user_id): now_ts})
        pipe.expire(online_zset_key(), ONLINE_WINDOW_SECONDS * 2)
        pipe.hincrby(daily_hash_key(day), "api_requests", 1)
        pipe.expire(daily_hash_key(day), DAILY_REDIS_TTL_SECONDS)
        await pipe.execute()
    except RedisError:
        logger.debug("Redis 采集用户活跃指标降级", user_id=user_id)


async def record_metric(field: MetricField, delta: int = 1, *, day: date | None = None) -> None:
    """原子累加指定日维度业务指标；Redis 异常静默降级。"""
    if delta == 0:
        return
    target_day = day or _today_utc()
    key = daily_hash_key(target_day)
    try:
        pipe = get_redis().pipeline(transaction=False)
        pipe.hincrby(key, field, delta)
        pipe.expire(key, DAILY_REDIS_TTL_SECONDS)
        await pipe.execute()
    except RedisError:
        logger.debug("Redis 采集业务指标降级", metric_field=field)


async def read_day_redis_metrics(day: date) -> tuple[int, dict[str, int], bool]:
    """读取指定日期在 Redis 中的 DAU 与计数 Hash；返回 (dau, counters, redis_ok)。"""
    try:
        client = get_redis()
        dau = int(await client.pfcount(dau_hll_key(day)))
        raw_hash = await client.hgetall(daily_hash_key(day))
        counters = {field: int(raw_hash.get(field, 0) or 0) for field in DAILY_COUNTER_FIELDS}
        return dau, counters, True
    except (RedisError, ValueError, TypeError):
        return 0, {field: 0 for field in DAILY_COUNTER_FIELDS}, False


async def read_realtime_snapshot(day: date | None = None) -> RealtimeSnapshot:
    """读取 5 分钟实时在线人数、今日 DAU 与今日实时计数器。"""
    target_day = day or _today_utc()
    now_ts = int(time.time())
    try:
        client = get_redis()
        await client.zremrangebyscore(online_zset_key(), "-inf", now_ts - ONLINE_WINDOW_SECONDS)
        online = int(await client.zcount(online_zset_key(), now_ts - ONLINE_WINDOW_SECONDS, "+inf"))
        dau = int(await client.pfcount(dau_hll_key(target_day)))
        raw_hash = await client.hgetall(daily_hash_key(target_day))
        counters = {field: int(raw_hash.get(field, 0) or 0) for field in DAILY_COUNTER_FIELDS}
        return RealtimeSnapshot(
            online_users_5m=online,
            today_dau=dau,
            today_counters=counters,
            redis_connected=True,
        )
    except (RedisError, ValueError, TypeError):
        return RealtimeSnapshot(
            online_users_5m=0,
            today_dau=0,
            today_counters={field: 0 for field in DAILY_COUNTER_FIELDS},
            redis_connected=False,
        )


async def upsert_daily_metric_row(
    session: AsyncSession,
    *,
    day: date,
    active_users: int,
    counters: dict[str, int],
) -> None:
    """幂等刷盘到 system.daily_metrics：各指标取 GREATEST，避免多副本或重复刷盘覆盖更大值。"""
    values = {
        "metric_date": day,
        "active_users": max(0, int(active_users)),
        "new_users": max(0, int(counters.get("new_users", 0))),
        "chat_runs": max(0, int(counters.get("chat_runs", 0))),
        "chat_runs_completed": max(0, int(counters.get("chat_runs_completed", 0))),
        "chat_runs_failed": max(0, int(counters.get("chat_runs_failed", 0))),
        "documents_uploaded": max(0, int(counters.get("documents_uploaded", 0))),
        "mail_sent": max(0, int(counters.get("mail_sent", 0))),
        "mail_failed": max(0, int(counters.get("mail_failed", 0))),
        "api_requests": max(0, int(counters.get("api_requests", 0))),
        "updated_at": datetime.now(timezone.utc),
    }
    stmt = pg_insert(SystemDailyMetric).values(**values)
    excluded = stmt.excluded
    from sqlalchemy import func as sa_func

    stmt = stmt.on_conflict_do_update(
        index_elements=[SystemDailyMetric.metric_date],
        set_={
            "active_users": sa_func.greatest(SystemDailyMetric.active_users, excluded.active_users),
            "new_users": sa_func.greatest(SystemDailyMetric.new_users, excluded.new_users),
            "chat_runs": sa_func.greatest(SystemDailyMetric.chat_runs, excluded.chat_runs),
            "chat_runs_completed": sa_func.greatest(SystemDailyMetric.chat_runs_completed, excluded.chat_runs_completed),
            "chat_runs_failed": sa_func.greatest(SystemDailyMetric.chat_runs_failed, excluded.chat_runs_failed),
            "documents_uploaded": sa_func.greatest(SystemDailyMetric.documents_uploaded, excluded.documents_uploaded),
            "mail_sent": sa_func.greatest(SystemDailyMetric.mail_sent, excluded.mail_sent),
            "mail_failed": sa_func.greatest(SystemDailyMetric.mail_failed, excluded.mail_failed),
            "api_requests": sa_func.greatest(SystemDailyMetric.api_requests, excluded.api_requests),
            "updated_at": excluded.updated_at,
        },
    )
    await session.execute(stmt)


async def flush_daily_metrics_to_db(*, days_back: int = 2) -> int:
    """周期性将最近 N 天 Redis 实时指标持久化到 PostgreSQL system.daily_metrics。"""
    today = _today_utc()
    flushed = 0
    async with open_session() as session:
        for offset in range(days_back):
            target_day = today - timedelta(days=offset)
            dau, counters, ok = await read_day_redis_metrics(target_day)
            if not ok:
                continue
            if dau == 0 and all(v == 0 for v in counters.values()):
                continue
            await upsert_daily_metric_row(session, day=target_day, active_users=dau, counters=counters)
            flushed += 1
        if flushed:
            await session.commit()
    return flushed
