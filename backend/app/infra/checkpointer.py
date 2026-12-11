# 创建专用于 LangGraph 的连接池。Docker 准备 checkpoint Schema，Saver 只负责运行时读写。

from langgraph.checkpoint.postgres.aio import AsyncPostgresSaver  # 引入 AsyncPostgresSaver，供下文使用。
from psycopg.rows import dict_row  # 引入 dict_row，供下文使用。
from psycopg_pool import AsyncConnectionPool  # 引入 AsyncConnectionPool，供下文使用。

from app.core.config import settings  # 引入 settings，供下文使用。
from sqlalchemy import text

from app.core.logging import get_logger  # 获取结构化日志器。
from app.infra.database import open_session

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。

_checkpoint_pool: AsyncConnectionPool | None = None  # 设置_checkpoint_pool并声明其类型。


# 为已经存在的检查点表建立专用连接池和 Saver。
async def init_checkpointer() -> AsyncPostgresSaver:  # 为已经存在的检查点表建立专用连接池和 Saver。
    """连接 Docker 初始化的 LangGraph 检查点表。"""
    global _checkpoint_pool  # 补全当前多行表达式的组成项。

    _checkpoint_pool = AsyncConnectionPool(  # 创建 AsyncConnectionPool 实例，结果存入_checkpoint_pool。
        conninfo=settings.db.checkpoint_url,  # 为调用传入 conninfo。
        min_size=1,  # 为调用传入 min_size。
        max_size=settings.db.checkpoint_pool_max_size,  # 为调用传入 max_size。
        kwargs={  # 提供具名参数。
            "autocommit": True,  # 将autocommit加入当前映射。
            "prepare_threshold": 0,  # 将prepare_threshold加入当前映射。
            "row_factory": dict_row,  # 将row_factory加入当前映射。
            "options": "-c search_path=checkpoint",  # 将options加入当前映射。
        },  # 结束当前键值映射。
        open=False,  # 为调用传入 open。
    )  # 结束 AsyncConnectionPool 的参数列表。
    await _checkpoint_pool.open()  # 等待open 的结果完成。
    await _checkpoint_pool.wait()  # 等待wait 的结果完成。

    checkpointer = AsyncPostgresSaver(_checkpoint_pool)  # 创建 AsyncPostgresSaver 实例，结果存入图检查点存储器。
    logger.info("LangGraph Checkpointer 初始化完成", schema="checkpoint")  # 记录关键运行进展。
    return checkpointer  # 返回图检查点存储器。


# 待使用检查点的操作收尾后关闭并清除连接池实例。
async def close_checkpointer() -> None:  # 待使用检查点的操作收尾后关闭并清除连接池实例。
    """应用关闭时释放 Checkpointer 连接池"""
    global _checkpoint_pool  # 补全当前多行表达式的组成项。
    if _checkpoint_pool is not None:  # 仅当条件成立时执行：_checkpoint_pool不指向空值。
        await _checkpoint_pool.close()  # 等待close 的结果完成。
        _checkpoint_pool = None  # 设置_checkpoint_pool。
        logger.info("LangGraph Checkpointer 连接池已关闭")  # 记录关键运行进展。


async def cleanup_orphan_checkpoints(*, batch_size: int = 200) -> int:
    """分批清理已无对应 conversation.threads 记录的孤儿检查点数据。"""
    async with open_session() as session:
        orphan_ids = list(await session.scalars(text("""
            SELECT thread_id FROM (
                SELECT DISTINCT thread_id FROM checkpoint.checkpoints
                UNION
                SELECT DISTINCT thread_id FROM checkpoint.checkpoint_blobs
                UNION
                SELECT DISTINCT thread_id FROM checkpoint.checkpoint_writes
            ) AS all_threads
            WHERE NOT EXISTS (
                SELECT 1 FROM conversation.threads AS t
                WHERE t.id = CASE
                    WHEN all_threads.thread_id ~* '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
                    THEN all_threads.thread_id::uuid
                    ELSE NULL
                END
            )
            LIMIT :batch_size
        """), {"batch_size": batch_size}))
        if not orphan_ids:
            return 0
        await session.execute(
            text("DELETE FROM checkpoint.checkpoint_writes WHERE thread_id = ANY(:ids)"),
            {"ids": orphan_ids},
        )
        await session.execute(
            text("DELETE FROM checkpoint.checkpoint_blobs WHERE thread_id = ANY(:ids)"),
            {"ids": orphan_ids},
        )
        await session.execute(
            text("DELETE FROM checkpoint.checkpoints WHERE thread_id = ANY(:ids)"),
            {"ids": orphan_ids},
        )
        await session.commit()
    logger.info("已清理孤儿检查点会话", count=len(orphan_ids))
    return len(orphan_ids)
