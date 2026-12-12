# 独立文档入库与异步事件消费进程入口。与 API 使用相同配置、数据库和文档目录。

import asyncio  # 启动独立事件循环。
from contextlib import suppress  # 优雅取消后台协程。
import signal  # 收到 Ctrl+C 或 SIGTERM 后停止领取新任务。
import sys  # Windows 下选择 psycopg 支持的事件循环。
from threading import Event  # 将停机状态传给文档解析线程。

from app.bootstrap import _resolve_agent_model, _workflow_model_defaults
from app.core.config import settings  # 读取 Worker 并发和日志配置。
from app.core.logging import configure_logging  # 初始化独立进程的结构化日志。
from app.infra.checkpointer import close_checkpointer, init_checkpointer
from app.infra.database import check_database, close_database  # 校验部署结构并释放连接。
from app.infra.llm import model_registry  # 关闭此进程持有的模型客户端。
from app.infra.milvus import close_milvus_store  # 关闭当前 Worker 的向量客户端。
from app.infra.mq import OutboxRelay, RabbitMqBroker, handle_resource_cleanup, register_mq_consumers
from app.infra.redis import close_redis
from app.modules.knowledge.ingestion.adapters import open_vector_index
from app.modules.knowledge.ingestion.parsers import parse_document_to_markdown
from app.modules.knowledge.ingestion.repairer import repair_parsed_markdown
from app.modules.knowledge.ingestion.splitter import ParentChildSplitter
from app.modules.knowledge.ingestion.strategies import IngestionStrategies
from app.modules.knowledge.ingestion.titles import normalize_document_headings
from app.modules.knowledge.ingestion.worker import run_ingestion_worker  # 执行持久队列消费。
from app.modules.knowledge.mq_handlers import make_knowledge_ingest_handler
from app.modules.models.service import refresh_model_catalog  # 在任务绑定向量集合前刷新目录。
from app.modules.runs.concurrency import RedisRunGateBackend, RunGate
from app.modules.runs.engine.graphs.orchestrator import build_main_graph
from app.modules.runs.engine.model_strategies import ModelIntentStrategy, ModelReviewStrategy
from app.modules.runs.engine.strategies import WorkflowStrategies
from app.modules.runs.mq_handlers import make_chat_compliance_handler
from app.modules.runs.thread_events import ThreadEventBus


async def main() -> None:  # 在单独进程管理队列资源。
    configure_logging(settings.logging.level)  # 与 API 采用一致的日志格式。
    concurrency = settings.rag.ingestion_concurrency  # 每个执行槽持有独立文档锁连接。
    if settings.db.pool_size > 0 and settings.db.max_overflow >= 0:  # 有界连接池需要为短事务留出容量。
        if concurrency >= settings.db.pool_size + settings.db.max_overflow:  # 防止所有连接被长任务占满。
            raise ValueError("入库并发必须为业务短事务保留连接，请调低 INGESTION_CONCURRENCY 或增大数据库池")  # 启动时暴露配置冲突。
    stop = Event()  # 停机信号可供解析线程和事件循环读取。
    for name in (signal.SIGINT, signal.SIGTERM):  # 本地 Ctrl+C 与服务管理器终止指令。
        signal.signal(name, lambda *_: stop.set())  # 在安全批次边界暂停任务。

    broker: RabbitMqBroker | None = None
    relay_task: asyncio.Task[None] | None = None
    checkpointer_ready = False
    try:  # 运行前先确认数据库初始化完成。
        await check_database()  # 连接并只读验证 Docker 提供的结构。
        strategies = IngestionStrategies(
            parse=parse_document_to_markdown,
            normalize_titles=normalize_document_headings,
            repair_markdown=repair_parsed_markdown,
            chunker=ParentChildSplitter(),
            open_index=open_vector_index,
        )
        wake = asyncio.Event()

        if settings.rabbitmq.enabled:
            checkpointer = await init_checkpointer()
            checkpointer_ready = True
            review_strategy = ModelReviewStrategy(
                _resolve_agent_model,
                policy_dir=settings.review.policy_path,
            )
            workflow_strategies = WorkflowStrategies(
                intent=ModelIntentStrategy(_resolve_agent_model),
                reply_model=_resolve_agent_model,
                review=review_strategy,
            )
            compliance_graph = build_main_graph(checkpointer, strategies=workflow_strategies)
            run_gate = RunGate(RedisRunGateBackend())
            thread_events = ThreadEventBus()

            broker = RabbitMqBroker(
                settings.rabbitmq.url,
                prefetch_count=settings.rabbitmq.prefetch_count,
                max_retries=settings.rabbitmq.max_retries,
                heartbeat=settings.rabbitmq.heartbeat,
                connect_timeout=settings.rabbitmq.connect_timeout,
                shutdown_drain_timeout=settings.rabbitmq.shutdown_drain_timeout,
            )
            await broker.connect()
            await register_mq_consumers(
                broker,
                on_resource_cleanup=handle_resource_cleanup,
                on_knowledge_ingest=make_knowledge_ingest_handler(wake=wake),
                on_chat_compliance=make_chat_compliance_handler(
                    review_strategy=review_strategy,
                    graph=compliance_graph,
                    gate=run_gate,
                    thread_events=thread_events,
                    model_defaults=_workflow_model_defaults,
                ),
            )
            relay = OutboxRelay(
                broker,
                poll_interval=settings.rabbitmq.outbox_poll_interval,
                batch_size=settings.rabbitmq.outbox_batch_size,
                max_publish_attempts=settings.rabbitmq.max_publish_attempts,
            )
            relay_task = asyncio.create_task(relay.run_forever(stop))

        await run_ingestion_worker(
            stop,
            refresh_model_catalog,
            strategies=strategies,
            concurrency=concurrency,
            wake=wake,
        )
    finally:  # 消费停止后先排空在途 MQ 消息，再统一释放此进程连接。
        if relay_task is not None:
            relay_task.cancel()
            with suppress(asyncio.CancelledError):
                await relay_task
        if broker is not None:
            await broker.close()
        if checkpointer_ready:
            await close_checkpointer()
        await close_redis()
        await model_registry.aclose()  # 关闭上游模型客户端。
        close_milvus_store()  # 关闭已用集合的客户端。
        await close_database()  # 释放 PostgreSQL 连接池。


if __name__ == "__main__":  # 支持 python -m app.worker 启动。
    asyncio.run(main(), loop_factory=asyncio.SelectorEventLoop if sys.platform == "win32" else None)  # 保留 Windows 异步数据库兼容性。
