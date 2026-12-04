from .models import KnowledgeUserSettings
# 管理知识库与文档的 SQL 读写边界。业务层负责选定操作范围，仓储负责提交状态与触发通知。

from datetime import datetime, timezone  # 读取或表示带时间信息的业务值。
from typing import Any  # 引入 Any，供下文使用。
from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from sqlalchemy import text, desc, select  # 构建数据库查询。
from sqlalchemy.ext.asyncio import AsyncSession  # 为异步数据库会话标注类型。

from app.modules.models.models import ModelEntry  # 查询当前索引代际。

from .chunk_models import KnowledgeParentChunk  # 引入 KnowledgeParentChunk，供下文使用。
from .ingestion.strategies import ParentChunk
from .retrieval.repository import ParentChunkRepository  # 引入 ParentChunkRepository，供下文使用。

from .models import IngestionJob, KnowledgeBase, KnowledgeDocument  # 使用知识库与入库的持久实体。
from .notifications import notify_ingestion_change, notify_ingestion_queued  # 引入 notify_ingestion_change，供下文使用。


class KnowledgeRepository:  # 定义 KnowledgeRepository 的数据结构与行为。
    """知识库、文档、入库尝试与父块的短事务边界。"""

    def __init__(self, session: AsyncSession) -> None:  # 初始化实例持有的依赖与内部状态。
        self.session = session  # 设置self.session。
        self.parent_repo = ParentChunkRepository(session)  # 创建 ParentChunkRepository 实例，结果存入self.parent_repo。

    async def list_kbs_by_user(self, user_id: int) -> list[KnowledgeBase]:  # 声明异步 list_kbs_by_user 入口，具体输入和返回值由签名约束。
        stmt = (  # order_by 的结果，结果存入stmt。
            select(KnowledgeBase)  # 使用select作为当前表达式的输入。
            .where(KnowledgeBase.user_id == user_id)  # 使用账户 ID作为当前表达式的输入。
            .order_by(desc(KnowledgeBase.updated_at))  # 使用desc作为当前表达式的输入。
        )  # 结束参数声明，进入函数体。
        result = await self.session.scalars(stmt)  # 等待scalars 的结果，结果存入result。
        return list(result.all())  # 返回展开为列表。

    # 声明异步 list_owned_kbs_by_ids 入口，具体输入和返回值由签名约束。
    async def list_owned_kbs_by_ids(self, user_id: int, kb_ids: list[UUID]) -> list[KnowledgeBase]:
        if not kb_ids:  # 仅当条件成立时执行：未满足知识库 ID 列表。
            return []  # 返回有序列表。
        stmt = select(KnowledgeBase).where(  # where 的结果，结果存入stmt。
            KnowledgeBase.user_id == user_id,  # 使用账户 ID作为当前表达式的输入。
            KnowledgeBase.id.in_(kb_ids),  # 使用知识库 ID 列表作为当前表达式的输入。
        )  # 结束 select(KnowledgeBase).where 的参数列表。
        result = await self.session.scalars(stmt)  # 等待scalars 的结果，结果存入result。
        return list(result.all())  # 返回展开为列表。

    # 按用户和知识库联合查询。配置修改等事务可获取行锁。
    async def get_owned_kb(self, user_id: int, kb_id: UUID, *, lock: bool = False) -> KnowledgeBase | None:  # 按用户和知识库联合查询。配置修改等事务可获取行锁。
        stmt = select(KnowledgeBase).where(  # where 的结果，结果存入stmt。
            KnowledgeBase.id == kb_id,  # 使用知识库 ID作为当前表达式的输入。
            KnowledgeBase.user_id == user_id,  # 使用账户 ID作为当前表达式的输入。
        )  # 结束 select(KnowledgeBase).where 的参数列表。
        return await self.session.scalar(stmt.with_for_update() if lock else stmt)  # 返回等待scalar 的结果。

    # 按用户和文档联合查询。加锁读刷新会话内实体，使并发后判断基于最新状态。
    async def get_owned_doc(self, user_id: int, doc_id: UUID, *, lock: bool = False) -> KnowledgeDocument | None:
        stmt = select(KnowledgeDocument).where(  # where 的结果，结果存入stmt。
            KnowledgeDocument.id == doc_id,  # 使用文档 ID作为当前表达式的输入。
            KnowledgeDocument.user_id == user_id,  # 使用账户 ID作为当前表达式的输入。
        )  # 结束 select(KnowledgeDocument).where 的参数列表。
        if lock:  # 仅当条件成立时执行：lock。
            stmt = stmt.with_for_update().execution_options(populate_existing=True)  # execution_options 的结果，结果存入stmt。
        return await self.session.scalar(stmt)  # 返回等待scalar 的结果。

    async def latest_job(self, doc_id: UUID) -> IngestionJob | None:  # 声明异步 latest_job 入口，具体输入和返回值由签名约束。
        return await self.session.scalar(  # 返回等待scalar 的结果。
            select(IngestionJob).where(IngestionJob.doc_id == doc_id).order_by(IngestionJob.id.desc()).limit(1)  # 使用固定值明确本项参数。
        )  # 结束 self.session.scalar 的参数列表。

    # 全局消费锁由 Worker 持有。异常退出留下的解析或索引任务也可重新领取。
    async def create_kb(  # 声明异步 create_kb 入口，具体输入和返回值由签名约束。
        self,  # 由 Python 传入当前实例。
        *,  # 后续参数只能按名称传入。
        user_id: int,  # 传入账户 ID。
        name: str,  # 接收参数 name，类型由签名约束。
        description: str,  # 传入可读约束说明。
        config: dict[str, Any],  # 传入执行配置。
        embedding_model: str,  # 传入索引向量模型。
    ) -> KnowledgeBase:  # 使用KnowledgeBase作为当前表达式的输入。
        kb = KnowledgeBase(  # 创建 KnowledgeBase 实例，结果存入kb。
            user_id=user_id,  # 提供账户 ID。
            name=name,  # 为调用传入 name。
            description=description,  # 提供可读约束说明。
            config=config,  # 提供执行配置。
            embedding_model=embedding_model,  # 提供索引向量模型。
        )  # 结束 KnowledgeBase 的参数列表。
        self.session.add(kb)  # 把当前对象纳入会话或集合。
        await self.session.commit()  # 等待提交事务并持久化操作完成。
        await self.session.refresh(kb)  # 等待refresh 的结果完成。
        return kb  # 返回kb。

    async def update_kb_config(  # 声明异步 update_kb_config 入口，具体输入和返回值由签名约束。
        self, kb: KnowledgeBase, config: dict[str, Any], embedding_model: str,  # 传入当前实例。
    ) -> KnowledgeBase:  # 使用KnowledgeBase作为当前表达式的输入。
        kb.config = config  # 设置kb.config。
        kb.embedding_model = embedding_model  # 设置kb.embedding_model。
        kb.updated_at = datetime.now(timezone.utc)  # now 的结果，结果存入kb.updated_at。
        await self.session.commit()  # 等待提交事务并持久化操作完成。
        await self.session.refresh(kb)  # 等待refresh 的结果完成。
        return kb  # 返回kb。

    # 用一条查询投影文档和最新尝试，避免入库状态切换时混读两个事务快照。
    async def list_documents_with_jobs(  # 用一条查询投影文档和最新尝试，避免入库状态切换时混读两个事务快照。
        self, user_id: int, kb_id: UUID | None = None,  # 传入当前实例。
    ) -> list[tuple[KnowledgeDocument, IngestionJob | None]]:  # 使用list作为当前表达式的输入。
        latest = (  # scalar_subquery 的结果，结果存入latest。
            select(IngestionJob.id)  # 使用select作为当前表达式的输入。
            # 关联查询只看当前文档的尝试。ID 最大的是最近一次提交。
            .where(IngestionJob.doc_id == KnowledgeDocument.id)  # 使用IngestionJob作为当前表达式的输入。
            .order_by(IngestionJob.id.desc())  # 使用IngestionJob作为当前表达式的输入。
            .limit(1)  # 使用固定值明确本项参数。
            .correlate(KnowledgeDocument)  # 使用KnowledgeDocument作为当前表达式的输入。
            .scalar_subquery()  # 使用correlate 的结果的 scalar_subquery作为当前表达式的输入。
        )  # 结束参数声明，进入函数体。
        stmt = (  # order_by 的结果，结果存入stmt。
            select(KnowledgeDocument, IngestionJob)  # 使用select作为当前表达式的输入。
            # 外连接保留还未提交入库的 uploaded 文档，此时任务对象为 None。
            .outerjoin(IngestionJob, IngestionJob.id == latest)  # 使用latest作为当前表达式的输入。
            .where(KnowledgeDocument.user_id == user_id)  # 使用账户 ID作为当前表达式的输入。
            .order_by(KnowledgeDocument.created_at.desc())  # 使用KnowledgeDocument作为当前表达式的输入。
        )  # 结束参数声明，进入函数体。
        if kb_id is not None:  # 仅当条件成立时执行：知识库 ID不指向空值。
            stmt = stmt.where(KnowledgeDocument.kb_id == kb_id)  # where 的结果，结果存入stmt。
        return [(doc, job) for doc, job in await self.session.execute(stmt)]  # 返回逐项生成的列表。

    async def list_docs_by_kb(self, kb_id: UUID) -> list[KnowledgeDocument]:  # 声明异步 list_docs_by_kb 入口，具体输入和返回值由签名约束。
        stmt = (  # order_by 的结果，结果存入stmt。
            select(KnowledgeDocument)  # 使用select作为当前表达式的输入。
            .where(KnowledgeDocument.kb_id == kb_id)  # 使用知识库 ID作为当前表达式的输入。
            .order_by(desc(KnowledgeDocument.created_at))  # 使用desc作为当前表达式的输入。
        )  # 结束参数声明，进入函数体。
        result = await self.session.scalars(stmt)  # 等待scalars 的结果，结果存入result。
        return list(result.all())  # 返回展开为列表。

    # 写入原文件引用和待入库状态，提交后通知列表刷新。
    async def create_document(self, doc: KnowledgeDocument) -> KnowledgeDocument:  # 写入原文件引用和待入库状态，提交后通知列表刷新。
        self.session.add(doc)  # 把当前对象纳入会话或集合。
        await notify_ingestion_change(self.session, doc.user_id)  # 等待notify_ingestion_change 的结果完成。
        await self.session.commit()  # 等待提交事务并持久化操作完成。
        await self.session.refresh(doc)  # 等待refresh 的结果完成。
        return doc  # 返回doc。

    # 原子提交文档处理态和独立尝试。重试追加一行，保留此前的执行结果。
    async def queue_document(  # 原子提交文档处理态和独立尝试。重试追加一行，保留此前的执行结果。
        self, doc: KnowledgeDocument, chunking: dict[str, Any], embedding_model: str, *, reuse_parent_chunks: bool = False,  # 传入当前实例。
    ) -> IngestionJob:  # 使用IngestionJob作为当前表达式的输入。
        # 创建不可变的本次入库参数快照，后续只更新阶段、错误和时间。
        job = IngestionJob(  # 创建 IngestionJob 实例，结果存入job。
            user_id=doc.user_id,
            doc_id=doc.id, chunking=chunking, embedding_model=embedding_model, reuse_parent_chunks=reuse_parent_chunks,  # 冻结执行参数。
            catalog_id=await self.session.scalar(select(ModelEntry.catalog_id).where(ModelEntry.id == embedding_model)),  # 保存入队时的索引代际。
        )  # 结束 IngestionJob 的参数列表。
        # 任务插入和文档进入 processing 使用同一个提交，避免队列漏领。
        self.session.add(job)  # 把当前对象纳入会话或集合。
        doc.status = "processing"  # 文档与任务原子进入后台处理状态。
        doc.updated_at = datetime.now(timezone.utc)  # 刷新文档列表时间。
        await notify_ingestion_queued(self.session)  # 提交后唤醒独立 Worker。
        await notify_ingestion_change(self.session, doc.user_id)  # 同步用户的文档列表。
        await self.session.commit()  # 等待提交事务并持久化操作完成。
        return job  # 返回job。

    # 声明异步 get_parent_chunks_for_reindex 入口，具体输入和返回值由签名约束。
    async def get_parent_chunks_for_reindex(self, doc_id: UUID) -> list[ParentChunk]:
        stmt = select(KnowledgeParentChunk).where(KnowledgeParentChunk.doc_id == doc_id)
        rows = await self.session.scalars(stmt)
        return [
            ParentChunk(id=row.id, doc_id=row.doc_id, section_path=row.section_path, content=row.content)
            for row in rows
        ]

    # 在同一业务事务内写父块、更新统计和发布就绪状态。
    async def mark_document_ready(  # 在同一业务事务内写父块、更新统计和发布就绪状态。
        self,  # 由 Python 传入当前实例。
        *,  # 后续参数只能按名称传入。
        doc: KnowledgeDocument,  # 接收参数 doc，类型由签名约束。
        job: IngestionJob,  # 接收参数 job，类型由签名约束。
        kb: KnowledgeBase,  # 接收参数 kb，类型由签名约束。
        parent_chunks: list[ParentChunk],
        child_count: int,  # 接收参数 child_count，类型由签名约束。
    ) -> KnowledgeDocument:  # 使用KnowledgeDocument作为当前表达式的输入。
        if not job.reuse_parent_chunks:  # 仅当条件成立时执行：未满足job的 reuse_parent_chunks。
            rows = [
                KnowledgeParentChunk(id=chunk.id, doc_id=doc.id, section_path=chunk.section_path, content=chunk.content)
                for chunk in parent_chunks
            ]
            await self.parent_repo.replace_for_document(doc.id, rows)
        now = datetime.now(timezone.utc)  # now 的结果，结果存入now。
        # 父块、计数及文档状态一起成功后才能被 PostgreSQL 检索回表使用。
        doc.status = "ready"  # 设置doc.status。
        # 同一次提交结束尝试，部分索引会自动移除该活跃任务。
        job.status = "succeeded"  # 记录成功终态。
        job.lease_token = None  # 释放领取凭证。
        job.lease_until = None  # 终态任务无需续租。
        job.finished_at = now  # 设置job.finished_at。
        doc.parent_chunks = len(parent_chunks)  # 统计元素数量，结果存入doc.parent_chunks。
        doc.child_chunks = child_count  # 设置doc.child_chunks。
        doc.updated_at = now  # 设置doc.updated_at。
        kb.updated_at = now  # 设置kb.updated_at。
        await notify_ingestion_change(self.session, doc.user_id)  # 等待notify_ingestion_change 的结果完成。
        await self.session.commit()  # 等待提交事务并持久化操作完成。
        return doc  # 返回已提交且仍可读的对象。

    # 保留这次尝试的失败详情，由文档记录提供当前可用性状态。
    async def mark_document_failed(self, doc: KnowledgeDocument, job: IngestionJob, error_message: str) -> None:  # 保留这次尝试的失败详情，由文档记录提供当前可用性状态。
        now = datetime.now(timezone.utc)  # now 的结果，结果存入now。
        doc.status = "failed"  # 设置doc.status。
        doc.updated_at = now  # 设置doc.updated_at。
        job.status = "failed"  # 保存失败终态。
        job.lease_token = None  # 清除领取凭证。
        job.lease_until = None  # 用户可发起独立的重试。
        job.started_at = job.started_at or now  # 设置job.started_at。
        # 失败详情按列长截断，并保留在历史尝试行供定位问题。
        job.error_message = error_message[:1000]  # 设置job.error_message。
        job.finished_at = now  # 设置job.finished_at。
        await notify_ingestion_change(self.session, doc.user_id)  # 等待notify_ingestion_change 的结果完成。
        await self.session.commit()  # 等待提交事务并持久化操作完成。

    # 控制该文档是否参加召回，向量无需随开关重写。
    async def set_document_enabled(self, doc: KnowledgeDocument, enabled: bool) -> KnowledgeDocument:  # 控制该文档是否参加召回，向量无需随开关重写。
        doc.enabled = enabled  # 设置doc.enabled。
        doc.updated_at = datetime.now(timezone.utc)  # now 的结果，结果存入doc.updated_at。
        await self.session.commit()  # 等待提交事务并持久化操作完成。
        await self.session.refresh(doc)  # 等待refresh 的结果完成。
        return doc  # 返回doc。

    async def delete_document(self, doc: KnowledgeDocument) -> None:  # 声明异步 delete_document 入口，具体输入和返回值由签名约束。
        await self.session.delete(doc)  # 等待按指定条件移除记录完成。
        await self.session.commit()  # 等待提交事务并持久化操作完成。

    async def delete_kb(self, kb: KnowledgeBase) -> None:  # 声明异步 delete_kb 入口，具体输入和返回值由签名约束。
        await self.session.delete(kb)  # 等待按指定条件移除记录完成。
        await self.session.commit()  # 等待提交事务并持久化操作完成。


    async def get_user_settings(self, user_id: int) -> KnowledgeUserSettings | None:
        return await self.session.get(KnowledgeUserSettings, user_id)

    async def save_mineru_token(self, user_id: int, ciphertext: bytes | None) -> KnowledgeUserSettings:
        now = datetime.now(timezone.utc)
        record = await self.session.get(KnowledgeUserSettings, user_id)
        if record is None:
            record = KnowledgeUserSettings(
                user_id=user_id,
                mineru_token_ciphertext=ciphertext,
                created_at=now,
                updated_at=now,
            )
            self.session.add(record)
        else:
            record.mineru_token_ciphertext = ciphertext
            record.updated_at = now
        await self.session.commit()
        await self.session.refresh(record)
        return record

    async def list_vector_generations_for_doc(self, doc_id: UUID) -> list[tuple[str, UUID]]:
        stmt = (
            select(IngestionJob.embedding_model, IngestionJob.catalog_id)
            .where(IngestionJob.doc_id == doc_id, IngestionJob.catalog_id.is_not(None))
            .distinct()
        )
        return [(model, cid) for model, cid in (await self.session.execute(stmt)).all() if cid is not None]

    async def list_vector_generations_for_kb(self, kb_id: UUID) -> list[tuple[str, UUID]]:
        stmt = (
            select(IngestionJob.embedding_model, IngestionJob.catalog_id)
            .join(KnowledgeDocument, IngestionJob.doc_id == KnowledgeDocument.id)
            .where(KnowledgeDocument.kb_id == kb_id, IngestionJob.catalog_id.is_not(None))
            .distinct()
        )
        return [(model, cid) for model, cid in (await self.session.execute(stmt)).all() if cid is not None]

    async def queue_reindex_for_model(self, model_id: str, catalog_id: UUID) -> int:
        """将使用指定向量模型的已就绪文档切回处理中并入队重建任务（与调用方共享同一事务）。"""
        result = await self.session.execute(text(
            """
            WITH ready AS (
                SELECT d.id, d.user_id, prior.chunking
                FROM knowledge.documents AS d
                JOIN knowledge.bases AS kb ON kb.id = d.kb_id
                JOIN LATERAL (
                    SELECT chunking FROM knowledge.ingestion_jobs
                    WHERE doc_id = d.id AND status = 'succeeded'
                    ORDER BY id DESC LIMIT 1
                ) AS prior ON true
                WHERE kb.embedding_model = :model_id AND d.status = 'ready'
                FOR UPDATE OF d
            ), reset AS (
                UPDATE knowledge.documents AS d
                SET status = 'processing', parent_chunks = 0, child_chunks = 0, updated_at = now()
                FROM ready WHERE d.id = ready.id
                RETURNING d.id, d.user_id, ready.chunking
            ), jobs AS (
                INSERT INTO knowledge.ingestion_jobs (doc_id, user_id, chunking, embedding_model, reuse_parent_chunks, catalog_id)
                SELECT id, user_id, chunking, :model_id, true, :catalog_id FROM reset RETURNING doc_id
            )
            SELECT ready.user_id FROM jobs JOIN ready ON ready.id = jobs.doc_id
            """
        ), {"model_id": model_id, "catalog_id": catalog_id})
        user_ids = list(result.scalars())
        if user_ids:
            await notify_ingestion_queued(self.session)
        for user_id in set(user_ids):
            await notify_ingestion_change(self.session, user_id)
        return len(user_ids)
