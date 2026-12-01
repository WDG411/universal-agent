# 集中管理模型注册表、业务数据库、图检查点、向量库和入库任务的生命周期。请求通过 app.state 复用同一组实例。

import asyncio
from contextlib import asynccontextmanager, suppress
from threading import Event

from fastapi import FastAPI

from app.core.config import settings
from app.core.logging import get_logger
from app.infra.checkpointer import close_checkpointer, init_checkpointer
from app.infra.database import check_database, close_database
from app.infra.llm import DEFAULT_MODELS_YAML, init_model_registry, model_registry
from app.infra.milvus import close_milvus_store, init_milvus_store
from app.modules.knowledge.ingestion.worker import ensure_ingestion_schema, run_ingestion_worker
from app.modules.knowledge.notifications import KnowledgeNotifications
from app.modules.knowledge.retrieval.retriever import HybridParentRetriever
from app.modules.runs.concurrency import RunGate
from app.modules.runs.engine.registry import init_agent_registry
from app.modules.runs.repository import RunAttemptRepository, ensure_run_schema

logger = get_logger(__name__)


# 启动完成后才开始接收请求。关闭时先让入库 Worker 停在可恢复的位置，再停止通知监听和释放连接。
@asynccontextmanager
async def lifespan(app: FastAPI):
    """FastAPI 生命周期管理：初始化模型池、数据库、Checkpointer、Milvus 与 AgentRegistry"""
    logger.info("应用启动中", app_name=settings.app.name, host=settings.app.host, port=settings.app.port)

    try:
        llm_registry = init_model_registry(DEFAULT_MODELS_YAML, eager=True)
        await check_database()
        # 本地已有数据卷可能使用旧版本表结构，启动时在数据库锁保护下补齐兼容迁移。
        await ensure_ingestion_schema()
        await ensure_run_schema()
        checkpointer = await init_checkpointer()
        init_milvus_store()
        agent_registry = init_agent_registry(checkpointer)

        app.state.checkpointer = checkpointer
        app.state.agent_registry = agent_registry
        # 执行权由同一应用内的发送、恢复和删除入口共享，确保它们看到相同的会话占用状态。
        app.state.run_gate = RunGate()
        app.state.run_attempts = RunAttemptRepository()
        app.state.knowledge_retriever = HybridParentRetriever()

        logger.info(
            "应用初始化完成",
            loaded_models=llm_registry.list_models(),
            loaded_embeddings=llm_registry.list_embeddings(),
            loaded_rerankers=llm_registry.list_rerankers(),
            agents=[s.agent_id for s in agent_registry.list_specs()],
        )
        stop_ingestion = Event()
        app.state.knowledge_notifications = KnowledgeNotifications()
        # 通知监听负责收消息，入库 Worker 负责任务消费，两者都独立于具体 HTTP 连接。
        listener = asyncio.create_task(app.state.knowledge_notifications.listen())
        ingestion = asyncio.create_task(run_ingestion_worker(stop_ingestion))
        try:
            yield
        finally:
            stop_ingestion.set()
            try:
                await ingestion
            finally:
                listener.cancel()
                with suppress(asyncio.CancelledError):
                    await listener
    finally:
        logger.info("应用关闭中，开始释放基础设施连接")
        await model_registry.aclose()
        close_milvus_store()
        await close_checkpointer()
        await close_database()

