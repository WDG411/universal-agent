# 控制台数据大屏聚合服务：融合 PostgreSQL 长期持久化数据（system.daily_metrics + 核心业务表）与 Redis 实时计数。

from datetime import date, datetime, timedelta, timezone

from pydantic import BaseModel, Field
from sqlalchemy import func, select
from sqlalchemy.ext.asyncio import AsyncSession

from app.infra.analytics import (
    ANALYTICS_OVERVIEW_CACHE_TTL_SECONDS,
    analytics_overview_cache_key,
    read_realtime_snapshot,
    upsert_daily_metric_row,
)
from app.infra.redis import cache_get_json, cache_set_json
from app.modules.auth.models import LoginSession, User
from app.modules.conversations.models import ChatThread
from app.modules.knowledge.models import KnowledgeBase, KnowledgeDocument
from app.modules.models.models import ModelEntry, ModelPlatform
from app.modules.runs.repository import RunAttempt

from .models import SystemAnnouncement, SystemDailyMetric, SystemMailAccount


class AnalyticsRealtimeSummary(BaseModel):
    online_users_5m: int
    today_dau: int
    today_chat_runs: int
    today_api_requests: int
    active_sessions: int
    redis_connected: bool


class AnalyticsTotalsSummary(BaseModel):
    total_users: int
    active_users: int
    total_threads: int
    total_runs: int
    total_knowledge_bases: int
    total_documents: int
    ready_documents: int
    enabled_mail_accounts: int
    published_announcements: int
    total_parent_chunks: int = 0
    total_child_chunks: int = 0
    total_storage_bytes: int = 0
    total_models: int = 0
    total_platforms: int = 0
    avg_run_duration_ms: int = 0


class RunStatusBreakdown(BaseModel):
    completed: int = 0
    interrupted: int = 0
    cancelled: int = 0
    error: int = 0
    running: int = 0


class DocumentStatusBreakdown(BaseModel):
    ready: int = 0
    processing: int = 0
    uploaded: int = 0
    failed: int = 0


class CategoryCountItem(BaseModel):
    key: str
    count: int


class TopUserUsageItem(BaseModel):
    user_id: int
    username: str
    run_count: int = 0
    thread_count: int = 0
    kb_count: int = 0


class DailyMetricPoint(BaseModel):
    date: str
    active_users: int = 0
    new_users: int = 0
    chat_runs: int = 0
    chat_runs_completed: int = 0
    chat_runs_failed: int = 0
    documents_uploaded: int = 0
    mail_sent: int = 0
    mail_failed: int = 0
    api_requests: int = 0


class AnalyticsOverviewResponse(BaseModel):
    days: int
    generated_at: datetime
    realtime: AnalyticsRealtimeSummary
    totals: AnalyticsTotalsSummary
    run_status_breakdown: RunStatusBreakdown
    document_status_breakdown: DocumentStatusBreakdown = Field(default_factory=DocumentStatusBreakdown)
    model_kind_distribution: list[CategoryCountItem] = Field(default_factory=list)
    provider_distribution: list[CategoryCountItem] = Field(default_factory=list)
    top_active_users: list[TopUserUsageItem] = Field(default_factory=list)
    daily_series: list[DailyMetricPoint]


class ConsoleAnalyticsService:
    """为数据大屏提供低延迟、可扩展的综合运行视图。"""

    def __init__(self, session: AsyncSession) -> None:
        self.session = session

    async def get_overview(self, *, days: int = 14, force_refresh: bool = False) -> AnalyticsOverviewResponse:
        normalized_days = 7 if days <= 7 else (30 if days >= 30 else 14)
        cache_k = analytics_overview_cache_key(normalized_days)
        if not force_refresh:
            cached = await cache_get_json(cache_k)
            if isinstance(cached, dict):
                try:
                    return AnalyticsOverviewResponse.model_validate(cached)
                except Exception:
                    pass

        today = datetime.now(timezone.utc).date()
        start_day = today - timedelta(days=normalized_days - 1)
        start_dt = datetime.combine(start_day, datetime.min.time(), tzinfo=timezone.utc)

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

        # 2. 查询全站核心资产总量、在线会话、索引规模与平均对话耗时
        total_users = int(await self.session.scalar(select(func.count(User.id))) or 0)
        active_users_count = int(
            await self.session.scalar(select(func.count(User.id)).where(User.status == "active")) or 0
        )
        active_sessions = int(
            await self.session.scalar(
                select(func.count(LoginSession.id)).where(
                    LoginSession.revoked_at.is_(None),
                    LoginSession.expires_at > func.now(),
                )
            )
            or 0
        )
        total_threads = int(await self.session.scalar(select(func.count(ChatThread.id))) or 0)
        total_kbs = int(await self.session.scalar(select(func.count(KnowledgeBase.id))) or 0)
        total_docs = int(await self.session.scalar(select(func.count(KnowledgeDocument.id))) or 0)
        ready_docs = int(
            await self.session.scalar(
                select(func.count(KnowledgeDocument.id)).where(KnowledgeDocument.status == "ready")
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
        total_parent_chunks = int(
            await self.session.scalar(select(func.coalesce(func.sum(KnowledgeDocument.parent_chunks), 0))) or 0
        )
        total_child_chunks = int(
            await self.session.scalar(select(func.coalesce(func.sum(KnowledgeDocument.child_chunks), 0))) or 0
        )
        total_storage_bytes = int(
            await self.session.scalar(select(func.coalesce(func.sum(KnowledgeDocument.size_bytes), 0))) or 0
        )
        total_models = int(await self.session.scalar(select(func.count(ModelEntry.id))) or 0)
        total_platforms = int(await self.session.scalar(select(func.count(ModelPlatform.id))) or 0)
        avg_duration_sec = await self.session.scalar(
            select(func.avg(func.extract("epoch", RunAttempt.finished_at - RunAttempt.created_at))).where(
                RunAttempt.status == "completed",
                RunAttempt.finished_at.is_not(None),
            )
        )
        avg_run_duration_ms = max(0, int(round(float(avg_duration_sec) * 1000))) if avg_duration_sec else 0

        # 3. 对话执行状态分布
        status_rows = (
            await self.session.execute(
                select(RunAttempt.status, func.count(RunAttempt.id)).group_by(RunAttempt.status)
            )
        ).all()
        status_map = {str(st): int(cnt) for st, cnt in status_rows}
        total_runs = sum(status_map.values())
        breakdown = RunStatusBreakdown(
            completed=status_map.get("completed", 0),
            interrupted=status_map.get("interrupted", 0),
            cancelled=status_map.get("cancelled", 0),
            error=status_map.get("error", 0),
            running=status_map.get("running", 0),
        )

        # 4. 知识库文档状态分布、模型模态与供应商分布、高活跃用户 Top 5
        doc_status_rows = (
            await self.session.execute(
                select(KnowledgeDocument.status, func.count(KnowledgeDocument.id)).group_by(KnowledgeDocument.status)
            )
        ).all()
        doc_status_map = {str(st): int(cnt) for st, cnt in doc_status_rows}
        doc_breakdown = DocumentStatusBreakdown(
            ready=doc_status_map.get("ready", 0),
            processing=doc_status_map.get("processing", 0),
            uploaded=doc_status_map.get("uploaded", 0),
            failed=doc_status_map.get("failed", 0),
        )

        model_kind_rows = (
            await self.session.execute(
                select(ModelEntry.kind, func.count(ModelEntry.id))
                .group_by(ModelEntry.kind)
                .order_by(func.count(ModelEntry.id).desc())
            )
        ).all()
        model_kind_distribution = [CategoryCountItem(key=str(k), count=int(c)) for k, c in model_kind_rows]

        provider_rows = (
            await self.session.execute(
                select(ModelPlatform.provider, func.count(ModelPlatform.id))
                .group_by(ModelPlatform.provider)
                .order_by(func.count(ModelPlatform.id).desc())
            )
        ).all()
        provider_distribution = [CategoryCountItem(key=str(p), count=int(c)) for p, c in provider_rows]

        # 活跃用户 Top 5（按对话执行次数与会话数综合排序）
        thread_counts = {
            int(uid): int(cnt)
            for uid, cnt in (
                await self.session.execute(
                    select(ChatThread.user_id, func.count(ChatThread.id)).group_by(ChatThread.user_id)
                )
            ).all()
        }
        run_counts = {
            int(uid): int(cnt)
            for uid, cnt in (
                await self.session.execute(
                    select(ChatThread.user_id, func.count(RunAttempt.id))
                    .join(RunAttempt, RunAttempt.thread_id == ChatThread.id)
                    .group_by(ChatThread.user_id)
                )
            ).all()
        }
        kb_counts = {
            int(uid): int(cnt)
            for uid, cnt in (
                await self.session.execute(
                    select(KnowledgeBase.user_id, func.count(KnowledgeBase.id)).group_by(KnowledgeBase.user_id)
                )
            ).all()
        }
        all_users_basic = (
            await self.session.execute(select(User.id, User.username).order_by(User.id.asc()))
        ).all()
        top_active_users = sorted(
            (
                TopUserUsageItem(
                    user_id=int(uid),
                    username=str(uname),
                    run_count=run_counts.get(int(uid), 0),
                    thread_count=thread_counts.get(int(uid), 0),
                    kb_count=kb_counts.get(int(uid), 0),
                )
                for uid, uname in all_users_basic
            ),
            key=lambda item: (item.run_count, item.thread_count, item.kb_count, -item.user_id),
            reverse=True,
        )[:5]

        # 5. 读取 system.daily_metrics 持久历史 + 与源表历史/Redis 今日实时数据融合
        stored_rows = list(
            (
                await self.session.scalars(
                    select(SystemDailyMetric)
                    .where(SystemDailyMetric.metric_date >= start_day)
                    .order_by(SystemDailyMetric.metric_date.asc())
                )
            ).all()
        )
        by_day: dict[date, DailyMetricPoint] = {}
        for offset in range(normalized_days):
            d = start_day + timedelta(days=offset)
            by_day[d] = DailyMetricPoint(date=d.isoformat())

        for row in stored_rows:
            if row.metric_date in by_day:
                by_day[row.metric_date] = DailyMetricPoint(
                    date=row.metric_date.isoformat(),
                    active_users=row.active_users,
                    new_users=row.new_users,
                    chat_runs=row.chat_runs,
                    chat_runs_completed=row.chat_runs_completed,
                    chat_runs_failed=row.chat_runs_failed,
                    documents_uploaded=row.documents_uploaded,
                    mail_sent=row.mail_sent,
                    mail_failed=row.mail_failed,
                    api_requests=row.api_requests,
                )

        # 从核心业务表按日补充历史基准（确保新表刚上线时也能立刻展示已有历史曲线）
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
        run_daily_rows = (
            await self.session.execute(
                select(run_day_col, RunAttempt.status, func.count(RunAttempt.id))
                .where(RunAttempt.created_at >= start_dt)
                .group_by(run_day_col, RunAttempt.status)
            )
        ).all()
        run_totals_by_day: dict[date, dict[str, int]] = {}
        for d, st, cnt in run_daily_rows:
            if d in by_day:
                bucket = run_totals_by_day.setdefault(d, {"all": 0, "completed": 0, "error": 0})
                bucket["all"] += int(cnt)
                if st == "completed":
                    bucket["completed"] += int(cnt)
                elif st == "error":
                    bucket["error"] += int(cnt)
        for d, bucket in run_totals_by_day.items():
            by_day[d].chat_runs = max(by_day[d].chat_runs, bucket["all"])
            by_day[d].chat_runs_completed = max(by_day[d].chat_runs_completed, bucket["completed"])
            by_day[d].chat_runs_failed = max(by_day[d].chat_runs_failed, bucket["error"])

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

        # 融合今日 Redis 实时指标（取 max，兼顾秒级实时与持久化不回退）
        today_point = by_day[today]
        today_point.active_users = max(today_point.active_users, snapshot.today_dau)
        today_point.new_users = max(today_point.new_users, snapshot.today_counters["new_users"])
        today_point.chat_runs = max(today_point.chat_runs, snapshot.today_counters["chat_runs"])
        today_point.chat_runs_completed = max(
            today_point.chat_runs_completed, snapshot.today_counters["chat_runs_completed"]
        )
        today_point.chat_runs_failed = max(today_point.chat_runs_failed, snapshot.today_counters["chat_runs_failed"])
        today_point.documents_uploaded = max(
            today_point.documents_uploaded, snapshot.today_counters["documents_uploaded"]
        )
        today_point.mail_sent = max(today_point.mail_sent, snapshot.today_counters["mail_sent"])
        today_point.mail_failed = max(today_point.mail_failed, snapshot.today_counters["mail_failed"])
        today_point.api_requests = max(today_point.api_requests, snapshot.today_counters["api_requests"])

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
            run_status_breakdown=breakdown,
            document_status_breakdown=doc_breakdown,
            model_kind_distribution=model_kind_distribution,
            provider_distribution=provider_distribution,
            top_active_users=top_active_users,
            daily_series=[by_day[start_day + timedelta(days=i)] for i in range(normalized_days)],
        )
        await cache_set_json(
            cache_k,
            response.model_dump(mode="json"),
            ttl_seconds=ANALYTICS_OVERVIEW_CACHE_TTL_SECONDS,
        )
        return response
