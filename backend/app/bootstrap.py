# 管理 API 的模型、数据库、图检查点和向量库连接。后台入库由独立 Worker 负责。

import asyncio
from contextlib import asynccontextmanager

from fastapi import FastAPI

from app.core.config import settings
from app.core.logging import get_logger
from app.infra.analytics import flush_daily_metrics_to_db
from app.infra.checkpointer import cleanup_orphan_checkpoints, close_checkpointer, init_checkpointer
from app.infra.database import check_database, close_database
from app.infra.garbage_collector import (
    cleanup_expired_history_records,
    cleanup_orphan_minio_objects,
    cleanup_stale_voice_files,
)
from app.infra.llm import get_chat_model, get_role_model, model_registry
from app.infra.maintenance import MaintenanceJob, PeriodicMaintenanceRunner
from app.infra.milvus import close_milvus_store
from app.infra.pg_listener import PgNotificationMux
from app.infra.redis import close_redis
from app.infra.speech import warmup_sensevoice_model, warmup_silero_vad_model, warmup_streaming_asr_model
from app.modules.app_updates.service import release_hub
from app.modules.auth.sessions import REVOCATION_CHANNEL, cleanup_expired_sessions
from app.modules.auth.streams import SessionRevocations
from app.modules.knowledge.notifications import KnowledgeNotifications, _CHANNEL as KNOWLEDGE_CHANGE_CHANNEL
from app.modules.knowledge.retrieval.retriever import HybridParentRetriever
from app.modules.models.catalog_sync import refresh_model_catalog, set_catalog_listener_healthy
from app.modules.models.repository import CHANGE_CHANNEL as MODEL_CATALOG_CHANNEL
from app.modules.runs.concurrency import RedisRunGateBackend, RunGate
from app.modules.runs.engine.execution import RunExecution
from app.modules.runs.engine.graphs.orchestrator import build_main_graph
from app.modules.runs.engine.graphs.voice_graph import build_voice_graph
from app.modules.runs.engine.model_strategies import ModelIntentStrategy, ModelReviewStrategy
from app.modules.runs.engine.state import ModelSelection, WorkflowModelDefaults, WorkflowModelRole
from app.modules.runs.engine.strategies import ChatModel, WorkflowStrategies
from app.modules.runs.repository import RunAttemptRepository
from app.modules.runs.thread_events import ThreadEventBus
from app.modules.voice.service import VoiceService
from app.modules.voice.webrtc_session import get_livekit_session_manager

logger = get_logger(__name__)


def _workflow_model_defaults(user_id: int) -> WorkflowModelDefaults:
    bindings = model_registry.for_user(user_id).list_roles()
    roles: tuple[WorkflowModelRole, ...] = ("router", "chitchat", "normal", "reviewer")
    return {role: bindings[role] for role in roles if role in bindings}


def _resolve_agent_model(role: WorkflowModelRole, selection: ModelSelection) -> ChatModel:
    if selection.user_id is None:
        raise ValueError("模型选择缺少账号上下文")
    internal = role in ("router", "reviewer")
    if selection.model_id is None:
        return get_role_model(role, user_id=selection.user_id, disable_streaming=internal)
    return get_chat_model(
        selection.model_id,
        user_id=selection.user_id,
        with_fallback=not selection.is_override,
        disable_streaming=internal,
    )


def _build_pg_notification_mux(
    knowledge_notifications: KnowledgeNotifications,
    session_revocations: SessionRevocations,
) -> PgNotificationMux:
    """将 knowledge_ingestion_changed / auth_session_revoked / model_catalog_changed 收敛为单连接多通道复用。"""
    mux = PgNotificationMux(label="api_pg_notifications")

    mux.register(
        KNOWLEDGE_CHANGE_CHANNEL,
        knowledge_notifications._handle_notify,
        on_connect=knowledge_notifications._wake_all,
    )
    mux.register(
        REVOCATION_CHANNEL,
        session_revocations._handle_notify,
    )

    async def _on_model_catalog_connect() -> None:
        await refresh_model_catalog(force=True)
        set_catalog_listener_healthy(True)

    async def _on_model_catalog_notify(_channel: str, payload: str) -> None:
        if payload.isdecimal():
            owner = int(payload)
            if model_registry.is_cached(owner):
                await refresh_model_catalog(owner, force=True)

    mux.register(
        MODEL_CATALOG_CHANNEL,
        _on_model_catalog_notify,
        on_connect=_on_model_catalog_connect,
        on_disconnect=lambda: set_catalog_listener_healthy(False),
    )
    return mux


# 启动完成后开始接收请求。停机时先关闭通知监听，再释放请求所需连接。
@asynccontextmanager
async def lifespan(app: FastAPI):
    """FastAPI 生命周期管理：初始化模型池、数据库、Checkpointer、Milvus 与统一执行图"""
    logger.info("应用启动中", app_name=settings.app.name, host=settings.app.host, port=settings.app.port)

    try:
        await check_database()
        checkpointer = await init_checkpointer()
        strategies = WorkflowStrategies(
            intent=ModelIntentStrategy(_resolve_agent_model),
            reply_model=_resolve_agent_model,
            review=ModelReviewStrategy(_resolve_agent_model, policy_dir=settings.review.policy_path),
        )
        execution = RunExecution(
            build_main_graph(checkpointer, strategies=strategies),
            voice_graph=build_voice_graph(checkpointer, strategies=strategies),
            review_strategy=strategies.review,
            model_defaults=_workflow_model_defaults,
        )

        app.state.checkpointer = checkpointer
        app.state.execution = execution
        app.state.voice = VoiceService()
        app.state.run_gate = RunGate(RedisRunGateBackend())
        app.state.run_attempts = RunAttemptRepository()
        app.state.knowledge_retriever = HybridParentRetriever()
        app.state.thread_events = ThreadEventBus()

        logger.info("应用初始化完成", graph_version=execution.graph_version)
        app.state.knowledge_notifications = KnowledgeNotifications()
        app.state.session_revocations = SessionRevocations()
        pg_mux = _build_pg_notification_mux(
            app.state.knowledge_notifications,
            app.state.session_revocations,
        )
        app.state.pg_notification_mux = pg_mux
        pg_mux_listener = asyncio.create_task(pg_mux.run_forever())
        thread_events_listener = asyncio.create_task(app.state.thread_events.listen())
        await release_hub.start()
        app.state.release_hub = release_hub
        maintenance = PeriodicMaintenanceRunner([
            MaintenanceJob("orphan_checkpoints", cleanup_orphan_checkpoints),
            MaintenanceJob("expired_sessions", cleanup_expired_sessions),
            MaintenanceJob("stale_run_attempts", lambda: app.state.run_attempts.recover_stale_running(is_thread_active=app.state.run_gate.is_active)),
            MaintenanceJob("retired_model_registries", model_registry.drain_retired),
            MaintenanceJob("daily_metrics_flush", flush_daily_metrics_to_db),
            MaintenanceJob("stale_voice_files", cleanup_stale_voice_files),
            MaintenanceJob("orphan_minio_objects", cleanup_orphan_minio_objects),
            MaintenanceJob("expired_history_records", cleanup_expired_history_records),
        ])
        maintenance_task = asyncio.create_task(maintenance.run_forever())
        background_tasks: list[asyncio.Task[object]] = [
            pg_mux_listener,
            thread_events_listener,
            maintenance_task,
        ]
        if settings.voice.auto_download_sensevoice:
            background_tasks.append(asyncio.create_task(warmup_sensevoice_model(settings.voice.sensevoice_path)))
            background_tasks.append(asyncio.create_task(warmup_silero_vad_model(settings.voice.silero_vad_path)))
        background_tasks.append(
            asyncio.create_task(
                warmup_streaming_asr_model(
                    settings.voice.streaming_asr_path,
                    num_threads=settings.voice.num_threads,
                )
            )
        )
        try:
            yield
        finally:
            await get_livekit_session_manager().close_all()
            await execution.wait_background_reviews(timeout=5.0)
            await release_hub.stop()
            for task in background_tasks:
                task.cancel()
            await asyncio.gather(*background_tasks, return_exceptions=True)
    finally:
        logger.info("应用关闭中，开始释放基础设施连接")
        await model_registry.aclose()
        close_milvus_store()
        await close_checkpointer()
        await close_redis()
        await close_database()
