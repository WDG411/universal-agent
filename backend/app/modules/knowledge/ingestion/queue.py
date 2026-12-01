# PostgreSQL 保存队列和租约。每份文档的跨进程互斥独立于模型代际。

from datetime import timedelta  # 以固定间隔为租约续期。
from uuid import UUID, uuid4  # 按文档标识加锁并为每次领取生成独立凭证。

from sqlalchemy import func, or_, select, text, update  # 用短事务领取、续期和更新队列。
from sqlalchemy.ext.asyncio import AsyncConnection, AsyncSession  # 连接持有文档锁，会话只用于短事务。

from app.modules.models.models import ModelEntry  # 查询当前模型代际。
from ..models import ACTIVE_INGESTION_STATUSES, IngestionJob, KnowledgeDocument  # 映射可领任务和文档。
from ..notifications import notify_ingestion_change  # 将领取和阶段推进通知给文档所有者。

LEASE_DURATION = timedelta(seconds=60)  # Worker 崩溃且连接断开后，其他进程可在租约到期后接手。
HEARTBEAT_SECONDS = 15  # 正常任务在到期前有多次续租机会。
_DOCUMENT_LOCK_NAMESPACE = 79810241  # 让文档标识只落在此应用的入库锁空间。


class LeaseLost(Exception):  # 领取凭证已过期或被替换时停止执行。
    """当前 Worker 已失去任务所有权。"""


async def claim(connection: AsyncConnection) -> tuple[IngestionJob, KnowledgeDocument] | None:  # 领取一项可执行任务。
    async with AsyncSession(bind=connection, expire_on_commit=False) as session:  # 仅领取阶段需要数据库事务。
        rows = (await session.execute(  # 批量略过同一文档仍由活跃 Worker 持有的候选。
            select(IngestionJob, KnowledgeDocument)  # 取得任务快照和原文件位置。
            .join(KnowledgeDocument, KnowledgeDocument.id == IngestionJob.doc_id)  # 任务仍须关联活跃文档。
            .where(  # 可领任务包括排队和中断后未完成的尝试。
                IngestionJob.status.in_(ACTIVE_INGESTION_STATUSES),  # 排除历史终态。
                or_(IngestionJob.lease_until.is_(None), IngestionJob.lease_until <= func.clock_timestamp()),  # 仅领空闲或过期任务。
            )  # 结束领取条件。
            .order_by(IngestionJob.queued_at, IngestionJob.id)  # 按提交时间稳定抢占。
            .limit(16)  # 限制短事务一次占用的候选行。
            .with_for_update(of=IngestionJob, skip_locked=True)  # 跳过其他进程正在领取的任务。
        )).all()  # 在事务内读取并锁定候选。
        for job, doc in rows:  # 从最早能取得文档锁的任务开始。
            acquired = await session.scalar(  # 会话锁跨越领取事务，保护解析产物和向量的外部操作。
                text("SELECT pg_try_advisory_lock(hashtextextended(:document, :namespace))"),  # 锁键由文档 ID 决定。
                {"document": str(doc.id), "namespace": _DOCUMENT_LOCK_NAMESPACE},  # 使用统一命名空间。
            )  # 取得锁立即成功，已占用的项留给现有处理者。
            if not acquired:  # 租约到期时进程可能仍在关停，文档锁继续保护它。
                continue  # 让同一批其他文档仍能领取。
            try:  # 若取得锁后领取事务失败，关闭连接释放会话锁。
                if job.catalog_id is None:  # 为旧版本已排队的任务补齐代际快照。
                    job.catalog_id = await session.scalar(select(ModelEntry.catalog_id).where(ModelEntry.id == job.embedding_model))  # 对应当前模型。
                now = await session.scalar(select(func.clock_timestamp()))  # 统一使用数据库的时间。
                job.lease_token = uuid4()  # 每次领取使用新凭证，拒绝旧进程回写。
                job.lease_until = now + LEASE_DURATION  # 记录当前领取的可回收时间。
                job.started_at = job.started_at or now  # 保留这一业务尝试的首次启动时刻。
                job.status = "indexing" if job.reuse_parent_chunks else "parsing"  # 回传立即可见的入库阶段。
                await notify_ingestion_change(session, doc.user_id)  # 通知随领取事务一起提交。
                await session.commit()  # 释放任务行锁，会话级文档锁仍持有。
            except BaseException:  # 中途取消和写库失败都必须释放跨事务锁。
                await connection.invalidate()  # 丢弃持锁连接，避免将锁归还给连接池。
                raise  # 由 Worker 的消费循环记录并重试。
            return job, doc  # 只把已成功领取的任务交给消费者。
    return None  # 本次没有可执行的文档。


async def unlock_document(connection: AsyncConnection, document: UUID) -> None:  # 释放任务对应的会话锁。
    try:  # 只有成功释放才允许连接回到池中。
        await connection.execute(  # 释放领取时同一连接上的同一把锁。
            text("SELECT pg_advisory_unlock(hashtextextended(:document, :namespace))"),  # 精确定位文档锁。
            {"document": str(document), "namespace": _DOCUMENT_LOCK_NAMESPACE},  # 与领取使用相同参数。
        )  # 结束解锁操作。
        await connection.commit()  # 结束隐式事务，连接可安全复用。
    except BaseException:  # 连接异常或任务取消时可能来不及解锁。
        await connection.invalidate()  # 关闭物理连接，数据库自动释放会话锁。
        raise  # 保留原始失败供日志记录。


async def renew(connection: AsyncConnection, job: IngestionJob) -> bool:  # 续租只作用于当前仍有效的领取。
    renewed = await connection.scalar(  # 一条短写事务延长失效时间。
        update(IngestionJob)  # 更新持久租约。
        .where(  # 核对任务身份、领取凭证和有效期。
            IngestionJob.id == job.id,  # 当前尝试。
            IngestionJob.lease_token == job.lease_token,  # 当前领取者。
            IngestionJob.lease_until > func.clock_timestamp(),  # 比较实际数据库时间，过期任务不允许复活。
        )  # 结束续租保护条件。
        .values(lease_until=func.clock_timestamp() + LEASE_DURATION)  # 用数据库时钟向后延伸。
        .returning(IngestionJob.id)  # 按命中与否判定是否仍拥有任务。
    )  # 结束续租语句。
    await connection.commit()  # 持久化新的失效时间。
    return renewed is not None  # 未命中需要停止旧任务。


async def require_lease(session: AsyncSession, claim: IngestionJob, *, lock: bool = True) -> IngestionJob:  # 验证阶段或终态写入。
    query = select(IngestionJob).where(  # 针对当前领取读取数据库中的最新状态。
        IngestionJob.id == claim.id,  # 使用持久任务 ID。
        IngestionJob.lease_token == claim.lease_token,  # 凭证必须与领取一致。
        IngestionJob.lease_until > func.clock_timestamp(),  # 即使先前等待过模型锁，已到期仍不可发布。
    )  # 结束所有权过滤。
    current = await session.scalar(query.with_for_update() if lock else query)  # 写入时锁定当前行，排斥并发领取。
    if current is None:  # 状态或租约已变化。
        raise LeaseLost()  # 停止本次消费者。
    return current  # 返回事务中可写入的任务行。
