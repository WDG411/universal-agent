"""验证数据大屏 Redis 实时指标采集、PG 融合聚合、缓存与故障降级。"""

from datetime import date, datetime, timezone
from types import SimpleNamespace
from unittest.mock import AsyncMock, MagicMock

import pytest
from redis.exceptions import RedisError

from app.infra import analytics as analytics_infra
from app.infra import redis as redis_infra
from app.modules.console.analytics import ConsoleAnalyticsService


class _AnalyticsFakeRedis:
    """模拟 HyperLogLog / ZSET / HASH / Pipeline / KV。"""

    def __init__(self, *, fail: bool = False) -> None:
        self.hlls: dict[str, set[str]] = {}
        self.zsets: dict[str, dict[str, float]] = {}
        self.hashes: dict[str, dict[str, int]] = {}
        self.kv: dict[str, str] = {}
        self.fail = fail

    def _guard(self) -> None:
        if self.fail:
            raise RedisError("simulated redis outage")

    def pipeline(self, transaction: bool = False) -> "_FakePipeline":
        return _FakePipeline(self)

    async def pfcount(self, key: str) -> int:
        self._guard()
        return len(self.hlls.get(key, set()))

    async def zcount(self, key: str, min_score: float, max_score: str | float) -> int:
        self._guard()
        z = self.zsets.get(key, {})
        return sum(1 for score in z.values() if score >= float(min_score))

    async def hgetall(self, key: str) -> dict[str, str]:
        self._guard()
        return {k: str(v) for k, v in self.hashes.get(key, {}).items()}

    async def get(self, key: str) -> str | None:
        self._guard()
        return self.kv.get(key)

    async def set(self, key: str, value: str, ex: int | None = None) -> bool:
        self._guard()
        self.kv[key] = value
        return True


class _FakePipeline:
    def __init__(self, redis: _AnalyticsFakeRedis) -> None:
        self._r = redis
        self._ops: list[tuple] = []

    def pfadd(self, key: str, *values: str) -> "_FakePipeline":
        self._ops.append(("pfadd", key, values))
        return self

    def expire(self, key: str, ttl: int) -> "_FakePipeline":
        self._ops.append(("expire", key, ttl))
        return self

    def zadd(self, key: str, mapping: dict[str, float]) -> "_FakePipeline":
        self._ops.append(("zadd", key, mapping))
        return self

    def zremrangebyscore(self, key: str, min_s: str, max_s: float) -> "_FakePipeline":
        self._ops.append(("zremrangebyscore", key, min_s, max_s))
        return self

    def hincrby(self, key: str, field: str, delta: int) -> "_FakePipeline":
        self._ops.append(("hincrby", key, field, delta))
        return self

    async def execute(self) -> list[int]:
        self._r._guard()
        for op in self._ops:
            kind = op[0]
            if kind == "pfadd":
                self._r.hlls.setdefault(op[1], set()).update(op[2])
            elif kind == "zadd":
                self._r.zsets.setdefault(op[1], {}).update(op[2])
            elif kind == "zremrangebyscore":
                z = self._r.zsets.setdefault(op[1], {})
                for member in [m for m, s in z.items() if s <= float(op[3])]:
                    del z[member]
            elif kind == "hincrby":
                h = self._r.hashes.setdefault(op[1], {})
                h[op[2]] = h.get(op[2], 0) + int(op[3])
        return [1] * len(self._ops)


@pytest.mark.asyncio
async def test_redis_analytics_collect_and_snapshot(monkeypatch: pytest.MonkeyPatch) -> None:
    fake = _AnalyticsFakeRedis()
    monkeypatch.setattr(analytics_infra, "get_redis", lambda: fake)

    await analytics_infra.record_user_activity(101)
    await analytics_infra.record_user_activity(102)
    await analytics_infra.record_user_activity(101)  # 重复活跃不应重复计入 DAU
    await analytics_infra.record_metric("chat_runs", 3)
    await analytics_infra.record_metric("chat_runs_completed", 2)
    await analytics_infra.record_metric("documents_uploaded", 1)

    snap = await analytics_infra.read_realtime_snapshot()
    assert snap.redis_connected is True
    assert snap.online_users_5m == 2
    assert snap.today_dau == 2
    assert snap.today_counters["api_requests"] == 3
    assert snap.today_counters["chat_runs"] == 3
    assert snap.today_counters["chat_runs_completed"] == 2
    assert snap.today_counters["documents_uploaded"] == 1


@pytest.mark.asyncio
async def test_analytics_overview_merges_pg_and_redis_and_caches(monkeypatch: pytest.MonkeyPatch) -> None:
    fake = _AnalyticsFakeRedis()
    monkeypatch.setattr(analytics_infra, "get_redis", lambda: fake)
    monkeypatch.setattr(redis_infra, "get_redis", lambda: fake)

    await analytics_infra.record_user_activity(1)
    await analytics_infra.record_metric("chat_runs", 5)

    today = datetime.now(timezone.utc).date()
    session = AsyncMock()
    # 9 次 scalar 查询：total_users, active_users, active_sessions, total_threads,
    # total_kbs, total_docs, ready_docs, enabled_mail, published_ann
    session.scalar.side_effect = [12, 11, 3, 25, 4, 18, 15, 2, 1]

    stored_row = SimpleNamespace(
        metric_date=today,
        active_users=1,
        new_users=2,
        chat_runs=2,
        chat_runs_completed=2,
        chat_runs_failed=0,
        documents_uploaded=3,
        mail_sent=4,
        mail_failed=0,
        api_requests=10,
    )
    scalars_mock = MagicMock()
    scalars_mock.all.return_value = [stored_row]
    session.scalars.return_value = scalars_mock

    # 4 次 execute：status_rows, user_day, run_day, doc_day
    exec_status = MagicMock()
    exec_status.all.return_value = [("completed", 20), ("error", 2), ("interrupted", 1)]
    exec_empty = MagicMock()
    exec_empty.all.return_value = []
    session.execute.side_effect = [exec_status, exec_empty, exec_empty, exec_empty]

    service = ConsoleAnalyticsService(session)
    overview = await service.get_overview(days=7)

    assert overview.days == 7
    assert overview.realtime.redis_connected is True
    assert overview.realtime.online_users_5m == 1
    assert overview.realtime.today_chat_runs == 5  # 取 max(PG=2, Redis=5)
    assert overview.totals.total_users == 12
    assert overview.totals.total_runs == 23
    assert overview.run_status_breakdown.completed == 20
    assert overview.run_status_breakdown.error == 2
    assert len(overview.daily_series) == 7
    assert overview.daily_series[-1].date == today.isoformat()
    assert overview.daily_series[-1].mail_sent == 4

    # 二次查询应直接命中 30s 概览缓存，不再查库
    cached_overview = await service.get_overview(days=7)
    assert cached_overview.totals.total_users == 12
    assert session.scalar.await_count == 9


@pytest.mark.asyncio
async def test_analytics_degrades_gracefully_when_redis_down(monkeypatch: pytest.MonkeyPatch) -> None:
    fake = _AnalyticsFakeRedis(fail=True)
    monkeypatch.setattr(analytics_infra, "get_redis", lambda: fake)

    # 采集与快照都不抛异常
    await analytics_infra.record_user_activity(1)
    await analytics_infra.record_metric("mail_sent")
    snap = await analytics_infra.read_realtime_snapshot(date.today())
    assert snap.redis_connected is False
    assert snap.online_users_5m == 0
