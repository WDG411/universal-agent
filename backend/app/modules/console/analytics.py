# 控制台数据大屏聚合服务：融合 PostgreSQL 长期持久化数据（system.daily_metrics + 核心业务表）与 Redis 实时计数。

from datetime import date, datetime, timedelta, timezone

from sqlalchemy import func, select
from sqlalchemy.ext.asyncio import AsyncSession

from app.infra.analytics import (
    ANALYTICS_OVERVIEW_CACHE_TTL_SECONDS,
    analytics_overview_cache_key,
    read_realtime_snapshot,
    upsert_daily_metric_row,
)
from app.infra.redis import cache_get_json, cache_set_json
from app.infra.system_models import SystemAnnouncement, SystemDailyMetric, SystemMailAccount
from app.modules.auth.models import LoginSession, User
from app.modules.conversations.models import ChatThread
from app.modules.knowledge.models import KnowledgeBase, KnowledgeDocument
from app.modules.models.models import ModelEntry, ModelPlatform
from app.modules.runs.repository import RunAttempt

from .analytics_metrics import (
    apply_stored_daily_rows,
    build_document_metrics,
    build_run_metrics,
    build_top_active_users,
    init_daily_buckets,
    merge_daily_run_rows,
    normalize_days,
    overlay_today_realtime,
)
from .analytics_schemas import (
    AnalyticsOverviewResponse,
    AnalyticsRealtimeSummary,
    AnalyticsTotalsSummary,
    CategoryCountItem,
    DailyMetricPoint,
    DocumentStatusBreakdown,
    RunStatusBreakdown,
    TopUserUsageItem,
)

__all__ = [
    "AnalyticsOverviewResponse",
    "AnalyticsRealtimeSummary",
    "AnalyticsTotalsSummary",
    "CategoryCountItem",
    "ConsoleAnalyticsService",
    "DailyMetricPoint",
    "DocumentStatusBreakdown",
    "RunStatusBreakdown",
    "TopUserUsageItem",
]


class ConsoleAnalyticsService:
    """为数据大屏提供低延迟、可扩展的综合运行视图。"""

    def __init__(self, session: AsyncSession) -> None:
        self.session = session

    async def _try_read_cache(self, cache_key: str) -> AnalyticsOverviewResponse | None:
        cached = await cache_get_json(cache_key)
        if not isinstance(cached, dict):
            return None
        try:
            return AnalyticsOverviewResponse.model_validate(cached)
        except Exception:  # noqa: BLE001
            return None

    async def _load_scalar_counts(self) -> tuple[int, int, int]:
        active_sessions = int(
            await self.session.scalar(
                select(func.count(LoginSession.id)).where(
                    LoginSession.revoked_at.is_(None),
                    LoginSession.expires_at > func.now(),
                )
            )
            or 0
        )
        enabled_mail = int(
            await self.session.scalar(
                select(func.count(SystemMailAccount.id)).where(SystemMailAccount.enabled.is_(True))
            )
            or 0
        )
        published_ann = int(
            await self.session.scalar(
                select(func.count(SystemAnnouncement.id)).where(SystemAnnouncement.published.is_(True))
            )
            or 0
        )
        return active_sessions, enabled_mail, published_ann

    async def _load_run_metrics(self) -> tuple[int, int, RunStatusBreakdown]:
        rows = (
            await self.session.execute(
                select(
                    RunAttempt.status,
                    func.count(RunAttempt.id),
                    func.avg(func.extract("epoch", RunAttempt.finished_at - RunAttempt.created_at)).filter(
                        RunAttempt.finished_at.is_not(None)
                    ),
                ).group_by(RunAttempt.status)
            )
        ).all()
        return build_run_metrics(rows)

    async def _load_document_metrics(self) -> tuple[int, int, int, int, int, DocumentStatusBreakdown]:
        rows = (
            await self.session.execute(
                select(
                    KnowledgeDocument.status,
                    func.count(KnowledgeDocument.id),
                    func.coalesce(func.sum(KnowledgeDocument.parent_chunks), 0),
                    func.coalesce(func.sum(KnowledgeDocument.child_chunks), 0),
                    func.coalesce(func.sum(KnowledgeDocument.size_bytes), 0),
                ).group_by(KnowledgeDocument.status)
            )
        ).all()
        return build_document_metrics(rows)

    async def _load_model_distributions(self) -> tuple[list[CategoryCountItem], int, list[CategoryCountItem], int]:
        kind_rows = (
            await self.session.execute(
                select(ModelEntry.kind, func.count(ModelEntry.id))
                .group_by(ModelEntry.kind)
                .order_by(func.count(ModelEntry.id).desc())
            )
        ).all()
        kinds = [CategoryCountItem(key=str(k), count=int(c)) for k, c in kind_rows]

        provider_rows = (
            await self.session.execute(
                select(ModelPlatform.provider, func.count(ModelPlatform.id))
                .group_by(ModelPlatform.provider)
                .order_by(func.count(ModelPlatform.id).desc())
            )
        ).all()
        providers = [CategoryCountItem(key=str(p), count=int(c)) for p, c in provider_rows]
        return kinds, sum(i.count for i in kinds), providers, sum(i.count for i in providers)

    async def _load_user_rankings(self, *, limit: int = 5) -> tuple[int, int, int, int, list[TopUserUsageItem]]:
        """使用 SQL 聚合与 TOP-N 排序替代全表拉取到内存，并直接按 RunAttempt.user_id 聚合。"""
        user_totals_row = (
            await self.session.execute(
                select(
                    func.count(User.id),
                    func.count(User.id).filter(User.status == "active"),
                )
            )
        ).one()
        total_users = int(user_totals_row[0] or 0)
        active_users_count = int(user_totals_row[1] or 0)
        total_threads = int(await self.session.scalar(select(func.count(ChatThread.id))) or 0)
        total_kbs = int(await self.session.scalar(select(func.count(KnowledgeBase.id))) or 0)

        run_subq = (
            select(RunAttempt.user_id.label("uid"), func.count(RunAttempt.id).label("cnt"))
            .group_by(RunAttempt.user_id)
            .subquery()
        )
        thread_subq = (
            select(ChatThread.user_id.label("uid"), func.count(ChatThread.id).label("cnt"))
            .group_by(ChatThread.user_id)
            .subquery()
        )
        kb_subq = (
            select(KnowledgeBase.user_id.label("uid"), func.count(KnowledgeBase.id).label("cnt"))
            .group_by(KnowledgeBase.user_id)
            .subquery()
        )

        run_cnt = func.coalesce(run_subq.c.cnt, 0)
        thread_cnt = func.coalesce(thread_subq.c.cnt, 0)
        kb_cnt = func.coalesce(kb_subq.c.cnt, 0)

        top_rows = (
            await self.session.execute(
                select(
                    User.id,
                    User.username,
                    run_cnt.label("run_count"),
                    thread_cnt.label("thread_count"),
                    kb_cnt.label("kb_count"),
                )
                .outerjoin(run_subq, run_subq.c.uid == User.id)
                .outerjoin(thread_subq, thread_subq.c.uid == User.id)
                .outerjoin(kb_subq, kb_subq.c.uid == User.id)
                .order_by(run_cnt.desc(), thread_cnt.desc(), kb_cnt.desc(), User.id.asc())
                .limit(limit)
            )
        ).all()
        top_users = [
            TopUserUsageItem(
                user_id=int(uid),
                username=str(uname),
                run_count=int(rc),
                thread_count=int(tc),
                kb_count=int(kc),
            )
            for uid, uname, rc, tc, kc in top_rows
        ]
        return total_users, active_users_count, total_threads, total_kbs, top_users

    async def _load_daily_series(
        self,
        *,
        start_day: date,
        days: int,
        today: date,
        today_dau: int,
        today_counters: dict[str, int],
    ) -> list[DailyMetricPoint]:
        start_dt = datetime.combine(start_day, datetime.min.time(), tzinfo=timezone.utc)
        by_day = init_daily_buckets(start_day, days)

        stored_rows = (
            await self.session.scalars(
                select(SystemDailyMetric)
                .where(SystemDailyMetric.metric_date >= start_day)
                .order_by(SystemDailyMetric.metric_date.asc())
            )
        ).all()
        apply_stored_daily_rows(by_day, stored_rows)

        user_day_col = func.date(func.timezone("UTC", User.created_at))
        for d, cnt in (
            await self.session.execute(
                select(user_day_col, func.count(User.id))
                .where(User.created_at >= start_dt)
                .group_by(user_day_col)
            )
        ).all():
            if d in by_day:
                by_day[d].new_users = max(by_day[d].new_users, int(cnt))

        run_day_col = func.date(func.timezone("UTC", RunAttempt.created_at))
        run_rows = (
            await self.session.execute(
                select(run_day_col, RunAttempt.status, func.count(RunAttempt.id))
                .where(RunAttempt.created_at >= start_dt)
                .group_by(run_day_col, RunAttempt.status)
            )
        ).all()
        merge_daily_run_rows(by_day, run_rows)

        doc_day_col = func.date(func.timezone("UTC", KnowledgeDocument.created_at))
        for d, cnt in (
            await self.session.execute(
                select(doc_day_col, func.count(KnowledgeDocument.id))
                .where(KnowledgeDocument.created_at >= start_dt)
                .group_by(doc_day_col)
            )
        ).all():
            if d in by_day:
                by_day[d].documents_uploaded = max(by_day[d].documents_uploaded, int(cnt))

        overlay_today_realtime(by_day[today], today_dau=today_dau, today_counters=today_counters)
        return [by_day[start_day + timedelta(days=i)] for i in range(days)]

    async def get_overview(self, *, days: int = 14, force_refresh: bool = False) -> AnalyticsOverviewResponse:
        normalized_days = normalize_days(days)
        cache_k = analytics_overview_cache_key(normalized_days)
        if not force_refresh:
            if cached := await self._try_read_cache(cache_k):
                return cached

        today = datetime.now(timezone.utc).date()
        start_day = today - timedelta(days=normalized_days - 1)

        # 1. 读取 Redis 实时快照；强制刷新时顺带把当日实时计数落盘到 PG
        snapshot = await read_realtime_snapshot(today)
        if force_refresh and snapshot.redis_connected and (
            snapshot.today_dau > 0 or any(v > 0 for v in snapshot.today_counters.values())
        ):
            await upsert_daily_metric_row(
                self.session,
                day=today,
                active_users=snapshot.today_dau,
                counters=snapshot.today_counters,
            )
            await self.session.commit()

        # 2. 分别聚合各域指标并拼装响应
        active_sessions, enabled_mail, published_ann = await self._load_scalar_counts()
        total_runs, avg_run_duration_ms, run_breakdown = await self._load_run_metrics()
        (
            total_docs,
            ready_docs,
            total_parent_chunks,
            total_child_chunks,
            total_storage_bytes,
            doc_breakdown,
        ) = await self._load_document_metrics()
        model_kinds, total_models, providers, total_platforms = await self._load_model_distributions()
        total_users, active_users_count, total_threads, total_kbs, top_active_users = await self._load_user_rankings()
        daily_series = await self._load_daily_series(
            start_day=start_day,
            days=normalized_days,
            today=today,
            today_dau=snapshot.today_dau,
            today_counters=snapshot.today_counters,
        )
        today_point = daily_series[-1]

        response = AnalyticsOverviewResponse(
            days=normalized_days,
            generated_at=datetime.now(timezone.utc),
            realtime=AnalyticsRealtimeSummary(
                online_users_5m=snapshot.online_users_5m,
                today_dau=today_point.active_users,
                today_chat_runs=today_point.chat_runs,
                today_api_requests=today_point.api_requests,
                active_sessions=active_sessions,
                redis_connected=snapshot.redis_connected,
            ),
            totals=AnalyticsTotalsSummary(
                total_users=total_users,
                active_users=active_users_count,
                total_threads=total_threads,
                total_runs=total_runs,
                total_knowledge_bases=total_kbs,
                total_documents=total_docs,
                ready_documents=ready_docs,
                enabled_mail_accounts=enabled_mail,
                published_announcements=published_ann,
                total_parent_chunks=total_parent_chunks,
                total_child_chunks=total_child_chunks,
                total_storage_bytes=total_storage_bytes,
                total_models=total_models,
                total_platforms=total_platforms,
                avg_run_duration_ms=avg_run_duration_ms,
            ),
            run_status_breakdown=run_breakdown,
            document_status_breakdown=doc_breakdown,
            model_kind_distribution=model_kinds,
            provider_distribution=providers,
            top_active_users=top_active_users,
            daily_series=daily_series,
        )
        await cache_set_json(
            cache_k,
            response.model_dump(mode="json"),
            ttl_seconds=ANALYTICS_OVERVIEW_CACHE_TTL_SECONDS,
        )
        return response
