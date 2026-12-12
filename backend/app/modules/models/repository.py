# 一次目录修改持有版本行的锁。模型、角色绑定和版本号在同一个 PostgreSQL 事务内提交。

from collections.abc import Collection
from uuid import UUID  # 传递固定的索引代际。

from sqlalchemy import delete, select, text  # 构建数据库查询。
from sqlalchemy.ext.asyncio import AsyncSession  # 为异步数据库会话标注类型。

from .models import CatalogRevision, ModelEntry, ModelPlatform, RoleBinding

CHANGE_CHANNEL = "model_catalog_changed"  # 设置CHANGE_CHANNEL。


class ModelCatalogRepository:  # 定义 ModelCatalogRepository 的数据结构与行为。
    def __init__(self, session: AsyncSession) -> None:  # 初始化实例持有的依赖与内部状态。
        self.session = session  # 设置self.session。

    async def revision(self, user_id: int, *, writable: bool = False) -> CatalogRevision:  # 声明异步 revision 入口，具体输入和返回值由签名约束。
        # 读取方持共享锁，防止读取到一半时另一个进程替换模型或角色。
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
        model_ids: Collection[str] | None = None,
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
        if model_ids is not None:
            ids = tuple(model_ids)
            if not ids:
                return []
            statement = statement.where(ModelEntry.id.in_(ids))
        if require_enabled:
            statement = statement.where(ModelEntry.enabled.is_(True))
        return [(model, platform) for model, platform in await self.session.execute(statement)]

    async def roles(self, user_id: int) -> list[RoleBinding]:  # 声明异步 roles 入口，具体输入和返回值由签名约束。
        # 绑定行独立于展示名，模型重命名后职责关联保持一致。
        return list(await self.session.scalars(select(RoleBinding).where(RoleBinding.user_id == user_id).order_by(RoleBinding.role)))  # 返回展开为列表。

    async def referenced_roles(self, model_ids: Collection[str], user_id: int) -> list[str]:
        stmt = select(RoleBinding.role).where(RoleBinding.user_id == user_id, RoleBinding.model_id.in_(model_ids)).order_by(RoleBinding.role)
        return list(await self.session.scalars(stmt))

    async def clear_model_references(self, model_ids: Collection[str], user_id: int) -> None:
        """强制删除模型前解除模型目录内的默认职责绑定（外部领域引用由对应 ModelReferenceGuard 插件清理）。"""
        ids = tuple(model_ids)
        if not ids:
            return
        await self.session.execute(
            delete(RoleBinding).where(RoleBinding.user_id == user_id, RoleBinding.model_id.in_(ids))
        )

    async def notify_change(self, revision: CatalogRevision) -> int:  # 声明异步 notify_change 入口，具体输入和返回值由签名约束。
        # PostgreSQL 在事务成功提交后才向其他进程送出通知。
        # SQLAlchemy 在提交时将此改动和模型行一起刷新。失败时递增回滚。
        revision.version += 1  # 在原值基础上更新revision.version。
        # 监听进程只刷新收到通知的账号目录。
        await self.session.execute(text("SELECT pg_notify(:channel, :user_id)"), {"channel": CHANGE_CHANNEL, "user_id": str(revision.user_id)})  # 等待execute 的结果完成。
        return revision.version  # 返回revision的 version。
