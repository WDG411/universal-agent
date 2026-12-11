# 一次目录修改持有版本行的锁。模型、角色绑定和版本号在同一个 PostgreSQL 事务内提交。

from collections.abc import Collection
from uuid import UUID  # 传递固定的索引代际。

from sqlalchemy import delete, func, or_, select, text, update  # 构建数据库查询。
from sqlalchemy.ext.asyncio import AsyncSession  # 为异步数据库会话标注类型。

from app.modules.knowledge.repository import KnowledgeRepository  # 引入 notify_ingestion_change，供下文使用。
from app.modules.knowledge.models import ACTIVE_INGESTION_STATUSES, IngestionJob, KnowledgeBase, KnowledgeDocument

from .models import CatalogRevision, ModelEntry, ModelPlatform, RoleBinding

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

    async def platform_models(self, platform_id: UUID, user_id: int) -> list[ModelEntry]:
        return list(await self.session.scalars(
            select(ModelEntry).where(ModelEntry.platform_id == platform_id, ModelEntry.user_id == user_id)
        ))

    async def delete_platform_models(self, platform_id: UUID, user_id: int, model_ids: set[str]) -> None:
        await self.session.execute(delete(ModelEntry).where(
            ModelEntry.platform_id == platform_id, ModelEntry.user_id == user_id, ModelEntry.id.in_(model_ids),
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

    async def referenced_roles(self, model_ids: Collection[str], user_id: int) -> list[str]:
        stmt = select(RoleBinding.role).where(RoleBinding.user_id == user_id, RoleBinding.model_id.in_(model_ids)).order_by(RoleBinding.role)
        return list(await self.session.scalars(stmt))

    async def referenced_knowledge_bases(self, model_ids: Collection[str], user_id: int) -> list[str]:
        stmt = select(KnowledgeBase.name).where(KnowledgeBase.user_id == user_id, or_(
            KnowledgeBase.embedding_model.in_(model_ids),
            KnowledgeBase.rerank_model.in_(model_ids),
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

    async def clear_model_references(self, model_ids: Collection[str], user_id: int) -> None:
        """强制删除模型前解除默认职责绑定、清理知识库向量/重排引用并终止进行中的入库任务。"""
        ids = tuple(model_ids)
        if not ids:
            return
        await self.session.execute(
            delete(RoleBinding).where(RoleBinding.user_id == user_id, RoleBinding.model_id.in_(ids))
        )
        await self.session.execute(
            update(KnowledgeBase)
            .where(KnowledgeBase.user_id == user_id, KnowledgeBase.embedding_model.in_(ids))
            .values(embedding_model="", updated_at=func.now())
        )
        bases = list(await self.session.scalars(
            select(KnowledgeBase).where(KnowledgeBase.user_id == user_id, KnowledgeBase.rerank_model.in_(ids))
        ))
        for base in bases:
            config = dict(base.config or {})
            config["rerank_model"] = ""
            config["rerank_enabled"] = False
            base.config = config
        failed_jobs = await self.session.execute(
            update(IngestionJob)
            .where(
                IngestionJob.user_id == user_id,
                IngestionJob.embedding_model.in_(ids),
                IngestionJob.status.in_(ACTIVE_INGESTION_STATUSES),
            )
            .values(
                status="failed",
                error_message="关联向量模型已删除",
                started_at=func.coalesce(IngestionJob.started_at, func.now()),
                finished_at=func.now(),
                lease_token=None,
                lease_until=None,
            )
            .returning(IngestionJob.doc_id)
        )
        affected_doc_ids = set(failed_jobs.scalars())
        if affected_doc_ids:
            await self.session.execute(
                update(KnowledgeDocument)
                .where(
                    KnowledgeDocument.user_id == user_id,
                    KnowledgeDocument.id.in_(affected_doc_ids),
                    KnowledgeDocument.status == "processing",
                )
                .values(
                    status="failed",
                    parent_chunks=0,
                    child_chunks=0,
                    updated_at=func.now(),
                )
            )

    async def queue_reindex(self, model_id: str, catalog_id: UUID, *, user_id: int | None = None) -> int:
        # 复用知识库仓储在同一数据库事务内完成文档状态切换、重建入队与通知。
        return await KnowledgeRepository(self.session).queue_reindex_for_model(model_id, catalog_id, user_id=user_id)

    async def notify_change(self, revision: CatalogRevision) -> int:  # 声明异步 notify_change 入口，具体输入和返回值由签名约束。
        # PostgreSQL 在事务成功提交后才向其他进程送出通知。
        # SQLAlchemy 在提交时将此改动和模型行一起刷新。失败时递增回滚。
        revision.version += 1  # 在原值基础上更新revision.version。
        # 监听进程只刷新收到通知的账号目录。
        await self.session.execute(text("SELECT pg_notify(:channel, :user_id)"), {"channel": CHANGE_CHANNEL, "user_id": str(revision.user_id)})  # 等待execute 的结果完成。
        return revision.version  # 返回revision的 version。
