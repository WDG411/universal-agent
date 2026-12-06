# 控制台数据大屏纯聚合与指标计算函数（无数据库/Redis IO，便于单测与复用）。

from __future__ import annotations

from collections.abc import Iterable, Mapping, Sequence
from datetime import date, timedelta
from typing import Any

from .analytics_schemas import (
    DailyMetricPoint,
    DocumentStatusBreakdown,
    RunStatusBreakdown,
    TopUserUsageItem,
)


def normalize_days(days: int) -> int:
    if days <= 7:
        return 7
    return 30 if days >= 30 else 14


def build_run_metrics(rows: Iterable[tuple[Any, Any, Any]]) -> tuple[int, int, RunStatusBreakdown]:
    """根据按状态分组的运行统计行计算总运行数、已完成平均耗时与状态分布。"""
    status_map: dict[str, int] = {}
    avg_completed_sec: float | None = None
    for st, cnt, avg_sec in rows:
        key = str(st)
        status_map[key] = int(cnt)
        if key == "completed" and avg_sec is not None:
            avg_completed_sec = float(avg_sec)
    avg_ms = max(0, int(round(avg_completed_sec * 1000))) if avg_completed_sec else 0
    breakdown = RunStatusBreakdown(
        completed=status_map.get("completed", 0),
        interrupted=status_map.get("interrupted", 0),
        cancelled=status_map.get("cancelled", 0),
        error=status_map.get("error", 0),
        running=status_map.get("running", 0),
    )
    return sum(status_map.values()), avg_ms, breakdown


def build_document_metrics(
    rows: Iterable[tuple[Any, Any, Any, Any, Any]],
) -> tuple[int, int, int, int, int, DocumentStatusBreakdown]:
    """根据按状态分组的文档统计行计算总量、就绪数、分块数、存储字节数与状态分布。"""
    doc_status_map: dict[str, int] = {}
    parent_chunks = 0
    child_chunks = 0
    storage_bytes = 0
    for st, cnt, p_sum, c_sum, b_sum in rows:
        doc_status_map[str(st)] = int(cnt)
        parent_chunks += int(p_sum or 0)
        child_chunks += int(c_sum or 0)
        storage_bytes += int(b_sum or 0)
    ready_docs = doc_status_map.get("ready", 0)
    breakdown = DocumentStatusBreakdown(
        ready=ready_docs,
        processing=doc_status_map.get("processing", 0),
        uploaded=doc_status_map.get("uploaded", 0),
        failed=doc_status_map.get("failed", 0),
    )
    return sum(doc_status_map.values()), ready_docs, parent_chunks, child_chunks, storage_bytes, breakdown


def build_top_active_users(
    users_basic: Sequence[tuple[Any, Any, Any]],
    *,
    run_counts: Mapping[int, int],
    thread_counts: Mapping[int, int],
    kb_counts: Mapping[int, int],
    limit: int = 5,
) -> list[TopUserUsageItem]:
    """按运行数、会话数、知识库数降序取 Top N 活跃用户。"""
    ranked = sorted(
        (
            TopUserUsageItem(
                user_id=int(uid),
                username=str(uname),
                run_count=run_counts.get(int(uid), 0),
                thread_count=thread_counts.get(int(uid), 0),
                kb_count=kb_counts.get(int(uid), 0),
            )
            for uid, uname, _ in users_basic
        ),
        key=lambda item: (item.run_count, item.thread_count, item.kb_count, -item.user_id),
        reverse=True,
    )
    return ranked[:limit]


def init_daily_buckets(start_day: date, days: int) -> dict[date, DailyMetricPoint]:
    return {
        (d := start_day + timedelta(days=offset)): DailyMetricPoint(date=d.isoformat())
        for offset in range(days)
    }


def apply_stored_daily_rows(by_day: dict[date, DailyMetricPoint], stored_rows: Iterable[Any]) -> None:
    for row in stored_rows:
        if row.metric_date not in by_day:
            continue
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


def merge_daily_run_rows(by_day: dict[date, DailyMetricPoint], rows: Iterable[tuple[Any, Any, Any]]) -> None:
    totals: dict[date, dict[str, int]] = {}
    for d, st, cnt in rows:
        if d not in by_day:
            continue
        bucket = totals.setdefault(d, {"all": 0, "completed": 0, "error": 0})
        bucket["all"] += int(cnt)
        if st == "completed":
            bucket["completed"] += int(cnt)
        elif st == "error":
            bucket["error"] += int(cnt)
    for d, bucket in totals.items():
        by_day[d].chat_runs = max(by_day[d].chat_runs, bucket["all"])
        by_day[d].chat_runs_completed = max(by_day[d].chat_runs_completed, bucket["completed"])
        by_day[d].chat_runs_failed = max(by_day[d].chat_runs_failed, bucket["error"])


def overlay_today_realtime(
    today_point: DailyMetricPoint,
    *,
    today_dau: int,
    today_counters: Mapping[str, int],
) -> None:
    """将今日 Redis 实时计数与持久化日表取最大值融合，兼顾秒级实时与不回退。"""
    today_point.active_users = max(today_point.active_users, today_dau)
    for field_name in (
        "new_users",
        "chat_runs",
        "chat_runs_completed",
        "chat_runs_failed",
        "documents_uploaded",
        "mail_sent",
        "mail_failed",
        "api_requests",
    ):
        current = getattr(today_point, field_name)
        setattr(today_point, field_name, max(current, int(today_counters.get(field_name, 0))))
