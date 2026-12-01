# 创建专用于 LangGraph 的 psycopg 异步连接池。图状态所用 Schema 与业务表分开。

from langgraph.checkpoint.postgres.aio import AsyncPostgresSaver
from psycopg.rows import dict_row
from psycopg_pool import AsyncConnectionPool

from app.core.config import settings
from app.core.logging import get_logger

logger = get_logger(__name__)

_checkpoint_pool: AsyncConnectionPool | None = None


# 设定检查点连接的搜索路径和字典行格式，并在启动时初始化 LangGraph 需要的表。
async def init_checkpointer() -> AsyncPostgresSaver:
    """初始化 LangGraph PostgreSQL Checkpointer 并在独立 agent Schema 下完成幂等建表"""
    global _checkpoint_pool

    _checkpoint_pool = AsyncConnectionPool(
        conninfo=settings.db.checkpoint_url,
        min_size=1,
        max_size=5,
        kwargs={
            "autocommit": True,
            "prepare_threshold": 0,
            "row_factory": dict_row,
            "options": f"-c search_path={settings.db.agent_schema},public",
        },
        open=False,
    )
    await _checkpoint_pool.open()
    await _checkpoint_pool.wait()

    checkpointer = AsyncPostgresSaver(_checkpoint_pool)
    await checkpointer.setup()
    logger.info("LangGraph Checkpointer 初始化完成", schema=settings.db.agent_schema)
    return checkpointer


# 待使用检查点的操作收尾后关闭并清除连接池实例。
async def close_checkpointer() -> None:
    """应用关闭时释放 Checkpointer 连接池"""
    global _checkpoint_pool
    if _checkpoint_pool is not None:
        await _checkpoint_pool.close()
        _checkpoint_pool = None
        logger.info("LangGraph Checkpointer 连接池已关闭")
