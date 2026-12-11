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

    async def zremrangebyscore(self, key: str, min_score: str | float, max_score: float) -> int:
        self._guard()
        z = self.zsets.setdefault(key, {})
        stale = [m for m, s in z.items() if s <= float(max_score)]
        for m in stale:
            del z[m]
        return len(stale)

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
    # 3 次 scalar 查询：active_sessions, enabled_mail, published_ann
    session.scalar.side_effect = [3, 2, 1, 15, 4]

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

    def _exec(rows, *, one_row=None):
        m = MagicMock()
        m.all.return_value = rows
        if one_row is not None:
            m.one.return_value = one_row
        return m

    # 9 次 execute（PERF-02 SQL 聚合后较原先减少 2 次全表扫描）：
    # 1. run metrics (status, count, avg_sec)
    # 2. doc metrics (status, count, parent_chunks, child_chunks, size_bytes)
    # 3. model kinds, 4. providers
    # 5. user_totals (total, active), 6. top_active_users (id, username, run_cnt, thread_cnt, kb_cnt)
    # 7. user_day, 8. run_day, 9. doc_day
    session.execute.side_effect = [
        _exec([("completed", 20, 2.35), ("error", 2, None), ("interrupted", 1, None)]),
        _exec([("ready", 15, 100, 700, 8000000), ("processing", 2, 15, 120, 2000000), ("failed", 1, 5, 40, 485760)]),
        _exec([("chat", 5), ("embedding", 2), ("rerank", 1)]),
        _exec([("dashscope", 2), ("openai", 1)]),
        _exec([], one_row=(2, 2)),
        _exec([(1, "admin", 18, 10, 3), (2, "alice", 4, 5, 1)]),
        _exec([]),
        _exec([]),
        _exec([]),
    ]

    service = ConsoleAnalyticsService(session)
    overview = await service.get_overview(days=7)

    assert overview.days == 7
    assert overview.realtime.redis_connected is True
    assert overview.realtime.online_users_5m == 1
    assert overview.realtime.today_chat_runs == 5  # 取 max(PG=2, Redis=5)
    assert overview.totals.total_users == 2
    assert overview.totals.total_runs == 23
    assert overview.totals.total_child_chunks == 860
    assert overview.totals.avg_run_duration_ms == 2350
    assert overview.document_status_breakdown.ready == 15
    assert overview.document_status_breakdown.failed == 1
    assert overview.model_kind_distribution[0].key == "chat"
    assert overview.top_active_users[0].username == "admin"
    assert overview.top_active_users[0].run_count == 18
    assert len(overview.daily_series) == 7
    assert overview.daily_series[-1].date == today.isoformat()
    assert overview.daily_series[-1].mail_sent == 4

    # 二次查询应直接命中 30s 概览缓存，不再查库
    cached_overview = await service.get_overview(days=7)
    assert cached_overview.totals.total_users == 2
    assert session.scalar.await_count == 5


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
