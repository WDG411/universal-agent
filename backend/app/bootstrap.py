# 集中管理模型注册表、业务数据库、图检查点、向量库和入库任务的生命周期。请求通过 app.state 复用同一组实例。

import asyncio  # 使用 Python 异步任务与事件循环。
from contextlib import asynccontextmanager, suppress  # 将异步生成器用作资源上下文，并忽略指定的预期异常。
from threading import Event  # 引入 Event，供下文使用。

from fastapi import FastAPI  # 声明 ASGI 应用或使用其依赖注入。

from app.core.config import settings  # 引入 settings，供下文使用。
from app.core.logging import get_logger  # 获取结构化日志器。
from app.infra.checkpointer import close_checkpointer, init_checkpointer  # 释放图检查点连接池，并连接 LangGraph 检查点存储。
from app.infra.database import check_database, close_database  # 核对 Docker 已准备的业务表与检查点表，并释放业务数据库连接池。
from app.infra.llm import model_registry  # 引入 model_registry，供下文使用。
from app.infra.milvus import close_milvus_store, init_milvus_store  # 关闭 Milvus 连接，并初始化 Milvus 连接。
from app.modules.knowledge.ingestion.worker import run_ingestion_worker  # 消费后台入库任务。
from app.modules.knowledge.notifications import KnowledgeNotifications  # 建立知识库变更通知协调器。
from app.modules.knowledge.retrieval.retriever import HybridParentRetriever  # 创建支持多路召回与重排的父块检索器。
from app.modules.models.service import listen_for_model_changes, refresh_model_catalog  # 订阅模型目录刷新通知，并按数据库版本刷新进程内模型目录。
from app.modules.runs.concurrency import RunGate  # 创建会话执行权守卫。
from app.modules.runs.engine.execution import RunExecution  # 包装主图执行和流式翻译能力。
from app.modules.runs.engine.graphs.orchestrator import build_main_graph  # 编译可恢复的主图。
from app.modules.runs.repository import RunAttemptRepository  # 创建运行尝试仓储。

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。


# 启动完成后才开始接收请求。关闭时先让入库 Worker 停在可恢复的位置，再停止通知监听和释放连接。
@asynccontextmanager  # 将异步生成器用作资源上下文。
async def lifespan(app: FastAPI):  # 声明异步 lifespan 入口，具体输入和返回值由签名约束。
    """FastAPI 生命周期管理：初始化模型池、数据库、Checkpointer、Milvus 与统一执行图"""
    logger.info("应用启动中", app_name=settings.app.name, host=settings.app.host, port=settings.app.port)  # 记录关键运行进展。

    try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
        # Docker 已准备业务表和检查点表。应用先自检，再从数据库加载模型目录。
        await check_database()  # 等待核对 Docker 已准备的业务表与检查点表完成。
        await refresh_model_catalog(eager=True)  # 等待按数据库版本刷新进程内模型目录完成。
        checkpointer = await init_checkpointer()  # 等待连接 LangGraph 检查点存储，结果存入图检查点存储器。
        init_milvus_store()  # 初始化 Milvus 连接。
        # 编译唯一运行入口，工作流选择留给图中的路由节点。
        execution = RunExecution(build_main_graph(checkpointer))  # 包装主图执行和流式翻译能力，结果存入execution。

        app.state.checkpointer = checkpointer  # 历史查询和对话恢复共享同一套检查点存储。
        app.state.execution = execution  # 向发送与恢复接口提供统一编译后的图入口。
        # 执行权由同一应用内的发送、恢复和删除入口共享，确保它们看到相同的会话占用状态。
        app.state.run_gate = RunGate()  # 在发送、恢复和删除之间协调同一会话的独占执行权。
        app.state.run_attempts = RunAttemptRepository()  # 给每次 SSE 尝试记录独立状态与图版本。
        app.state.knowledge_retriever = HybridParentRetriever()  # 让聊天工具与召回测试共用同一检索实现。

        logger.info(  # 记录关键运行进展。
            "应用初始化完成",  # 提供当前调用所需的文本或标识。
            loaded_models=model_registry.list_models(),  # 为调用传入 loaded_models。
            loaded_embeddings=model_registry.list_embeddings(),  # 为调用传入 loaded_embeddings。
            loaded_rerankers=model_registry.list_rerankers(),  # 为调用传入 loaded_rerankers。
            graph_version=execution.graph_version,  # 提供执行图版本。
        )  # 结束参数声明，进入函数体。
        stop_ingestion = Event()  # 创建 Worker 可跨线程读取的停止标志。
        app.state.knowledge_notifications = KnowledgeNotifications()  # 建立知识库变更通知协调器，结果存入app.state.knowledge_notifications。
        # 通知监听负责收消息，入库 Worker 负责任务消费，两者都独立于具体 HTTP 连接。
        listener = asyncio.create_task(app.state.knowledge_notifications.listen())  # 启动独立的协程任务，结果存入listener。
        model_listener = asyncio.create_task(listen_for_model_changes())  # 启动独立的协程任务，结果存入model_listener。
        ingestion = asyncio.create_task(run_ingestion_worker(stop_ingestion, refresh_model_catalog))  # 启动独立的协程任务，结果存入ingestion。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            yield  # 将运行控制权交给调用方，返回后开始释放资源。
        finally:  # 无论任务成功、异常或取消，都执行资源收尾。
            stop_ingestion.set()  # 通知 Worker 在可恢复位置退出，避免半途写坏入库状态。
            try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
                await ingestion  # 等消费任务结束后再关闭其依赖的数据库和客户端。
            finally:  # 无论任务成功、异常或取消，都执行资源收尾。
                listener.cancel()  # 向异步任务发送取消信号。
                model_listener.cancel()  # 向异步任务发送取消信号。
                for task in (listener, model_listener):  # 逐项处理有序元组中的 task。
                    with suppress(asyncio.CancelledError):  # 在受控上下文中忽略指定的预期异常，退出时自动清理。
                        await task  # 等待task完成。
    finally:  # 无论任务成功、异常或取消，都执行资源收尾。
        logger.info("应用关闭中，开始释放基础设施连接")  # 记录关键运行进展。
        await model_registry.aclose()  # 关闭当前与已替换目录仍持有的模型客户端。
        close_milvus_store()  # 关闭 Milvus 连接。
        await close_checkpointer()  # 等待释放图检查点连接池完成。
        await close_database()  # 等待释放业务数据库连接池完成。

