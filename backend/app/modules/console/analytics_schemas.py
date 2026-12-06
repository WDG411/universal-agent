# 控制台数据大屏响应 DTO 定义（与查询和计算逻辑解耦）。

from datetime import datetime

from pydantic import BaseModel, Field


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
