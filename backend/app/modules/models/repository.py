# 一次目录修改持有版本行的锁。模型、角色绑定和版本号在同一个 PostgreSQL 事务内提交。

from collections.abc import Collection
from uuid import UUID  # 传递固定的索引代际。

from sqlalchemy import delete, or_, select, text  # 构建数据库查询。
from sqlalchemy.dialects.postgresql import insert
from sqlalchemy.ext.asyncio import AsyncSession  # 为异步数据库会话标注类型。

from app.modules.knowledge.notifications import notify_ingestion_change, notify_ingestion_queued  # 引入 notify_ingestion_change，供下文使用。
from app.modules.knowledge.models import IngestionJob, KnowledgeBase, KnowledgeDocument

from .models import CatalogRevision, ChatModelPreference, ModelEntry, ModelPlatform, RoleBinding

CHANGE_CHANNEL = "model_catalog_changed"  # 设置CHANGE_CHANNEL。


class ModelCatalogRepository:  # 定义 ModelCatalogRepository 的数据结构与行为。
    def __init__(self, session: AsyncSession) -> None:  # 初始化实例持有的依赖与内部状态。
        self.session = session  # 设置self.session。

    async def revision(self, user_id: int, *, writable: bool = False) -> CatalogRevision:  # 声明异步 revision 入口，具体输入和返回值由签名约束。
        # 读取方持共享锁，防止读取到一半时另一个进程替换模型或角色。
        # with_for_update 的结果，结果存入stmt。
        stmt = select(CatalogRevision).where(CatalogRevision.user_id == user_id).with_for_update(read=not writable)
        # 迁移保证版本行恰好存在一条。出现零行或多行应立即暴露数据库问题。
        return (await self.session.scalars(stmt)).one()  # 返回one 的结果。

    async def platforms(self, user_id: int) -> list[ModelPlatform]:  # 声明异步 platforms 入口，具体输入和返回值由签名约束。
        return list(await self.session.scalars(select(ModelPlatform).where(ModelPlatform.user_id == user_id).order_by(ModelPlatform.name, ModelPlatform.id)))  # 返回展开为列表。

    async def models(self, user_id: int) -> list[ModelEntry]:  # 声明异步 models 入口，具体输入和返回值由签名约束。
        # 同类型模型按 ID 稳定排序，前端刷新后不会随扫描顺序跳动。
        return list(await self.session.scalars(select(ModelEntry).where(ModelEntry.user_id == user_id).order_by(ModelEntry.kind, ModelEntry.id)))  # 返回展开为列表。

    async def platform_models(self, platform_id: UUID) -> list[ModelEntry]:
        return list(await self.session.scalars(select(ModelEntry).where(ModelEntry.platform_id == platform_id)))

    async def delete_platform_models(self, platform_id: UUID, model_ids: set[str]) -> None:
        await self.session.execute(delete(ModelEntry).where(
            ModelEntry.platform_id == platform_id, ModelEntry.id.in_(model_ids),
        ))

    async def platform_model_names(self, platform_id: UUID) -> set[str]:
        names = select(ModelEntry.upstream_name).where(ModelEntry.platform_id == platform_id)
        return set(await self.session.scalars(names))

    async def speech_models(
        self,
        user_id: int,
        kind: str,
        upstream_names: frozenset[str],
        *,
        model_id: str | None = None,
        require_enabled: bool = True,
    ) -> list[tuple[ModelEntry, ModelPlatform]]:
        statement = (
            select(ModelEntry, ModelPlatform)
            .join(ModelPlatform, ModelEntry.platform_id == ModelPlatform.id)
            .where(
                ModelPlatform.provider == "dashscope",
                ModelEntry.user_id == user_id,
                ModelEntry.kind == kind,
                ModelEntry.upstream_name.in_(upstream_names),
            )
            .order_by(ModelEntry.display_name, ModelEntry.id)
            .execution_options(populate_existing=True)
        )
        if model_id is not None:
            statement = statement.where(ModelEntry.id == model_id)
        if require_enabled:
            statement = statement.where(ModelEntry.enabled.is_(True))
        return [(model, platform) for model, platform in await self.session.execute(statement)]

    async def roles(self, user_id: int) -> list[RoleBinding]:  # 声明异步 roles 入口，具体输入和返回值由签名约束。
        # 绑定行独立于展示名，模型重命名后职责关联保持一致。
        return list(await self.session.scalars(select(RoleBinding).where(RoleBinding.user_id == user_id).order_by(RoleBinding.role)))  # 返回展开为列表。

    async def chat_preferences(self, user_id: int) -> dict[str, str]:
        stmt = select(ChatModelPreference.role, ChatModelPreference.model_id).where(
            ChatModelPreference.user_id == user_id,
        )
        return {role: model_id for role, model_id in await self.session.execute(stmt)}

    async def save_chat_preference(self, user_id: int, role: str, model_id: str | None) -> None:
        preference = ChatModelPreference
        if model_id is None:
            await self.session.execute(delete(preference).where(
                preference.user_id == user_id, preference.role == role,
            ))
            return
        stmt = insert(preference).values(user_id=user_id, role=role, model_id=model_id)
        await self.session.execute(stmt.on_conflict_do_update(
            index_elements=[preference.user_id, preference.role],
            set_={"model_id": stmt.excluded.model_id},
        ))

    async def referenced_roles(self, model_ids: Collection[str], user_id: int) -> list[str]:
        stmt = select(RoleBinding.role).where(RoleBinding.user_id == user_id, RoleBinding.model_id.in_(model_ids)).order_by(RoleBinding.role)
        return list(await self.session.scalars(stmt))

    async def referenced_knowledge_bases(self, model_ids: Collection[str], user_id: int) -> list[str]:
        stmt = select(KnowledgeBase.name).where(KnowledgeBase.user_id == user_id, or_(
            KnowledgeBase.embedding_model.in_(model_ids),
            KnowledgeBase.config["rerank_model"].astext.in_(model_ids),
        )).order_by(KnowledgeBase.name, KnowledgeBase.id)
        return list(await self.session.scalars(stmt))

    async def referenced_ingestion_jobs(
        self, model_ids: Collection[str], user_id: int,
    ) -> list[tuple[str, str, str]]:
        stmt = (
            select(KnowledgeDocument.file_name, KnowledgeBase.name, IngestionJob.status)
            .select_from(IngestionJob)
            .join(KnowledgeDocument, IngestionJob.doc_id == KnowledgeDocument.id)
            .join(KnowledgeBase, KnowledgeDocument.kb_id == KnowledgeBase.id)
            .where(IngestionJob.user_id == user_id, IngestionJob.embedding_model.in_(model_ids))
            .order_by(IngestionJob.id.desc())
        )
        return [(file_name, base_name, status) for file_name, base_name, status in await self.session.execute(stmt)]

    async def queue_reindex(self, model_id: str, catalog_id: UUID) -> int:  # 声明异步 queue_reindex 入口，具体输入和返回值由签名约束。
        # 只重建已就绪的索引。保留最近一次成功入库的分块策略，新尝试使用同一个逻辑模型 ID。
        # 等待execute 的结果，结果存入result。
        result = await self.session.execute(text(
            "\n"  # 保留 SQL 文本边界。
            "            WITH ready AS (\n"  # 先锁定并收集受向量配置变更影响的文档。
            "                SELECT d.id, d.user_id, prior.chunking\n"  # 保留文档所有者和原入库分块策略，分别用于通知和重建。
            "                FROM knowledge.documents AS d\n"  # 从上传文档中筛选需要重建的记录。
            "                JOIN knowledge.bases AS kb ON kb.id = d.kb_id\n"  # 按关联的知识库确定该文档使用的向量模型。
            "                JOIN LATERAL (\n"  # 按当前文档逐个查询最近一次成功入库的分块配置。
            "                    SELECT chunking FROM knowledge.ingestion_jobs\n"  # 从原任务历史读取分块快照。
            "                    WHERE doc_id = d.id AND status = 'succeeded'\n"  # 限制为成功记录，避免采用失败或未提交的分块配置。
            "                    ORDER BY id DESC LIMIT 1\n"  # 按尝试 ID 倒序取最后一次成功结果。
            "                ) AS prior ON true\n"  # 把这个文档自己的分块快照连回待重建记录。
            "                WHERE kb.embedding_model = :model_id AND d.status = 'ready'\n"  # 只处理使用指定模型且当前可正常检索的文档。
            "                FOR UPDATE OF d\n"  # 锁定文档行，保护状态切换和入队操作。
            "            ), reset AS (\n"  # 接着批量更新选中记录的入库状态。
            "                UPDATE knowledge.documents AS d\n"  # 将更新目标定位到原上传文档。
            "                SET status = 'processing', parent_chunks = 0, child_chunks = 0, updated_at = now()\n"  # 切回处理中并重置已就绪切片计数。
            "                FROM ready WHERE d.id = ready.id\n"  # 把更新限定在已被上一步筛选和加锁的文档。
            "                RETURNING d.id, d.user_id, ready.chunking\n"  # 把文档 ID 和原分块策略传给下一步。
            "            ), jobs AS (\n"  # 在同一个 SQL 操作中创建实际队列记录。
            "                INSERT INTO knowledge.ingestion_jobs (doc_id, user_id, chunking, embedding_model, reuse_parent_chunks, catalog_id)\n"  # 声明重建任务要写入的文档、分块策略、模型和复用标志。
            "                SELECT id, user_id, chunking, :model_id, true, :catalog_id FROM reset RETURNING doc_id\n"  # 用原父块与配置重建向量，并返回已入队的文档 ID。
            "            )\n"  # 结束队列写入步骤。
            "            SELECT ready.user_id FROM jobs JOIN ready ON ready.id = jobs.doc_id\n"  # 以入队成功文档的所有者名单为结果，用于提交时发进度通知。
            "        "), {"model_id": model_id, "catalog_id": catalog_id})  # 使用内部模型 ID作为当前表达式的输入。
        user_ids = list(result.scalars())  # 取得本次成功入队的文档拥有者。
        if user_ids:  # 有重建任务时唤醒消费者。
            await notify_ingestion_queued(self.session)  # 唤醒随模型切换事务一起提交。
        for user_id in set(user_ids):  # 逐项处理设置标志或创建去重集合中的 账户 ID。
            await notify_ingestion_change(self.session, user_id)  # 等待notify_ingestion_change 的结果完成。
        return len(user_ids)  # 返回统计元素数量。

    async def notify_change(self, revision: CatalogRevision) -> int:  # 声明异步 notify_change 入口，具体输入和返回值由签名约束。
        # PostgreSQL 在事务成功提交后才向其他进程送出通知。
        # SQLAlchemy 在提交时将此改动和模型行一起刷新。失败时递增回滚。
        revision.version += 1  # 在原值基础上更新revision.version。
        # 监听进程只刷新收到通知的账号目录。
        await self.session.execute(text("SELECT pg_notify(:channel, :user_id)"), {"channel": CHANGE_CHANNEL, "user_id": str(revision.user_id)})  # 等待execute 的结果完成。
        return revision.version  # 返回revision的 version。
