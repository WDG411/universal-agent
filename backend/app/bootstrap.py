# 管理 API 的模型、数据库、图检查点和向量库连接。后台入库由独立 Worker 负责。

import asyncio  # 使用 Python 异步任务与事件循环。
from contextlib import asynccontextmanager, suppress  # 将异步生成器用作资源上下文，并忽略指定的预期异常。

from fastapi import FastAPI  # 声明 ASGI 应用或使用其依赖注入。

from app.core.config import settings  # 引入 settings，供下文使用。
from app.core.logging import get_logger  # 获取结构化日志器。
from app.infra.analytics import flush_daily_metrics_to_db
from app.infra.checkpointer import cleanup_orphan_checkpoints, close_checkpointer, init_checkpointer  # 释放图检查点连接池，并连接 LangGraph 检查点存储。
from app.infra.maintenance import MaintenanceJob, PeriodicMaintenanceRunner
from app.infra.database import check_database, close_database  # 核对 Docker 已准备的业务表与检查点表，并释放业务数据库连接池。
from app.infra.redis import close_redis  # 释放 API 的 Redis 连接池。
from app.infra.llm import get_chat_model, get_role_model, model_registry
from app.infra.milvus import close_milvus_store  # 关闭 Milvus 连接。
from app.modules.auth.sessions import cleanup_expired_sessions
from app.modules.auth.streams import SessionRevocations  # 管理已建立 SSE 的授权撤销。
from app.modules.knowledge.notifications import KnowledgeNotifications  # 建立知识库变更通知协调器。
from app.modules.knowledge.retrieval.retriever import HybridParentRetriever  # 创建支持多路召回与重排的父块检索器。
from app.modules.models.service import listen_for_model_changes  # 订阅模型目录刷新通知，按需刷新已缓存账号目录。
from app.modules.runs.concurrency import RedisRunGateBackend, RunGate  # 创建会话执行权守卫。
from app.modules.runs.engine.execution import RunExecution  # 包装主图执行和流式翻译能力。
from app.modules.runs.engine.graphs.orchestrator import build_main_graph  # 编译可恢复的主图。
from app.modules.runs.engine.history import CheckpointHistory
from app.modules.runs.engine.model_strategies import ModelIntentStrategy, ModelReviewStrategy
from app.modules.runs.engine.state import ModelSelection, WorkflowModelDefaults, WorkflowModelRole
from app.modules.runs.engine.strategies import ChatModel, WorkflowStrategies
from app.modules.runs.repository import RunAttemptRepository  # 创建运行尝试仓储。
from app.modules.voice.service import VoiceService

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。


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


# 启动完成后开始接收请求。停机时先关闭通知监听，再释放请求所需连接。
@asynccontextmanager  # 将异步生成器用作资源上下文。
async def lifespan(app: FastAPI):  # 声明异步 lifespan 入口，具体输入和返回值由签名约束。
    """FastAPI 生命周期管理：初始化模型池、数据库、Checkpointer、Milvus 与统一执行图"""
    logger.info("应用启动中", app_name=settings.app.name, host=settings.app.host, port=settings.app.port)  # 记录关键运行进展。

    try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
        # Docker 已准备业务表和检查点表。应用先自检，再从数据库加载模型目录。
        await check_database()  # 等待核对 Docker 已准备的业务表与检查点表完成。
        checkpointer = await init_checkpointer()  # 等待连接 LangGraph 检查点存储，结果存入图检查点存储器。
        # 编译唯一运行入口，工作流选择留给图中的路由节点，合规审核策略由流适配器并行执行。
        strategies = WorkflowStrategies(
            intent=ModelIntentStrategy(_resolve_agent_model),
            reply_model=_resolve_agent_model,
            review=ModelReviewStrategy(_resolve_agent_model, policy_dir=settings.review.policy_path),
        )
        execution = RunExecution(
            build_main_graph(checkpointer, strategies=strategies),
            review_strategy=strategies.review,
            model_defaults=_workflow_model_defaults,
        )

        app.state.checkpointer = checkpointer  # 历史查询和对话恢复共享同一套检查点存储。
        app.state.execution = execution  # 向发送与恢复接口提供统一编译后的图入口。
        app.state.voice = VoiceService(CheckpointHistory(execution).get_completed_reply)
        # 执行权由同一应用内的发送、恢复和删除入口共享，确保它们看到相同的会话占用状态。
        app.state.run_gate = RunGate(RedisRunGateBackend())  # 跨进程协调同一会话的独占执行权。
        app.state.run_attempts = RunAttemptRepository()  # 给每次 SSE 尝试记录独立状态与图版本。
        app.state.knowledge_retriever = HybridParentRetriever()  # 让聊天工具与召回测试共用同一检索实现。

        logger.info(  # 记录关键运行进展。
            "应用初始化完成",  # 提供当前调用所需的文本或标识。
            graph_version=execution.graph_version,  # 提供执行图版本。
        )  # 结束参数声明，进入函数体。
        app.state.knowledge_notifications = KnowledgeNotifications()  # 建立知识库变更通知协调器，结果存入app.state.knowledge_notifications。
        # 知识库与模型通知监听由 API 进程统一持有。
        listener = asyncio.create_task(app.state.knowledge_notifications.listen())  # 启动独立的协程任务，结果存入listener。
        app.state.session_revocations = SessionRevocations()  # 按 sid 路由持久撤销通知。
        revocation_listener = asyncio.create_task(app.state.session_revocations.listen())  # 先注册会话通知的进程监听。
        model_listener = asyncio.create_task(listen_for_model_changes())  # 启动独立的协程任务，结果存入model_listener。
        maintenance = PeriodicMaintenanceRunner([
            MaintenanceJob("orphan_checkpoints", cleanup_orphan_checkpoints),
            MaintenanceJob("expired_sessions", cleanup_expired_sessions),
            MaintenanceJob("stale_run_attempts", lambda: app.state.run_attempts.recover_stale_running(is_thread_active=app.state.run_gate.is_active)),
            MaintenanceJob("retired_model_registries", model_registry.drain_retired),
            MaintenanceJob("daily_metrics_flush", flush_daily_metrics_to_db),
        ])
        maintenance_task = asyncio.create_task(maintenance.run_forever())
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            yield  # 将运行控制权交给调用方，返回后开始释放资源。
        finally:  # 无论任务成功、异常或取消，都执行资源收尾。
            for task in (listener, model_listener, revocation_listener, maintenance_task):  # 通知与维护任务随 API 停止。
                task.cancel()  # 断开空闲的监听连接。
            for task in (listener, model_listener, revocation_listener, maintenance_task):  # 等待连接释放完成。
                with suppress(asyncio.CancelledError):  # 取消是正常关闭路径。
                    await task  # 确认协程已退出。
    finally:  # 无论任务成功、异常或取消，都执行资源收尾。
        logger.info("应用关闭中，开始释放基础设施连接")  # 记录关键运行进展。
        await model_registry.aclose()  # 关闭当前与已替换目录仍持有的模型客户端。
        close_milvus_store()  # 关闭 Milvus 连接。
        await close_checkpointer()  # 等待释放图检查点连接池完成。
        await close_redis()  # 关闭认证缓存和限流连接池。
        await close_database()  # 等待释放业务数据库连接池完成。
