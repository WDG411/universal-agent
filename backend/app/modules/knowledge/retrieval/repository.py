# 负责检索所需的父块、文档可用性和知识库配置回表。实体正文从 PostgreSQL 读取。

from collections.abc import Sequence
from dataclasses import dataclass
from typing import Any
from uuid import UUID

from sqlalchemy import Boolean, case, column, delete, desc, select, table
from sqlalchemy.dialects.postgresql import JSONB
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.config import settings
from app.infra.database import open_session

from ..index import indexed_embedding_model
from ..chunk_models import KnowledgeParentChunk

# 仅以轻量化 Table 声明关联业务表字段，保持 app/rag 对业务模块的零反向依赖
_documents_table = table(
    "knowledge_documents",
    column("id"),
    column("enabled", Boolean),
    column("status"),
    schema=settings.db.biz_schema,
)
_knowledge_bases_table = table(
    "knowledge_bases",
    column("id"),
    column("user_id"),
    column("config", JSONB),
    column("updated_at"),
    schema=settings.db.biz_schema,
)


@dataclass(frozen=True, slots=True)
class KnowledgeIndexConfig:
    kb_id: UUID
    config: dict[str, Any]

    @property
    def embedding_model(self) -> str:
        return indexed_embedding_model(self.config)


class ParentChunkRepository:
    """RAG 父语义块仓储（操作 biz.knowledge_parent_chunks）"""

    def __init__(self, session: AsyncSession) -> None:
        self.session = session

    # 替换单文档父块，提交交给负责文档状态的事务。
    async def replace_for_document(
        self,
        doc_id: UUID,
        chunks: list[KnowledgeParentChunk],
    ) -> None:
        """原子替换指定文档的全部父块（写后不提交，交由外层业务事务统一控制）"""
        await self.session.execute(
            delete(KnowledgeParentChunk).where(KnowledgeParentChunk.doc_id == doc_id)
        )
        if chunks:
            self.session.add_all(chunks)

    # 只返回属于调用用户且文档已就绪并启用的证据。
    async def query_enabled_by_ids(
        self,
        user_id: int,
        parent_ids: list[UUID],
    ) -> list[KnowledgeParentChunk]:
        """批量回表查询已就绪、启用的完整父块。"""
        if not parent_ids:
            return []

        stmt = (
            select(KnowledgeParentChunk)
            .join(_documents_table, _documents_table.c.id == KnowledgeParentChunk.doc_id)
            .where(
                KnowledgeParentChunk.user_id == user_id,
                KnowledgeParentChunk.id.in_(parent_ids),
                _documents_table.c.enabled.is_(True),
                _documents_table.c.status == "ready",
            )
        )
        result = await self.session.scalars(stmt)
        return list(result.all())

    # 给长流或召回测试提供独立短数据库会话。
    @classmethod
    async def fetch_enabled_isolated(
        cls,
        user_id: int,
        parent_ids: list[UUID],
    ) -> list[KnowledgeParentChunk]:
        """独立短会话查询接口，供 Agent 工具层安全回查父块，不与长流复用请求 Session"""
        async with open_session() as session:
            return await cls(session).query_enabled_by_ids(user_id, parent_ids)

    # 读取允许范围的知识库配置，为检索策略和向量集合分组提供依据。
    @classmethod
    async def fetch_scoped_configs(
        cls,
        user_id: int,
        kb_ids: Sequence[UUID] | None,
    ) -> list[KnowledgeIndexConfig]:
        """按挂载顺序或最近更新顺序读取当前用户的索引配置。"""
        async with open_session() as session:
            stmt = select(_knowledge_bases_table.c.id, _knowledge_bases_table.c.config).where(
                _knowledge_bases_table.c.user_id == user_id
            )
            if kb_ids:
                stmt = stmt.where(_knowledge_bases_table.c.id.in_(list(kb_ids)))
                order = case(
                    {kb_id: position for position, kb_id in enumerate(dict.fromkeys(kb_ids))},
                    value=_knowledge_bases_table.c.id,
                )
                stmt = stmt.order_by(order)
            else:
                stmt = stmt.order_by(desc(_knowledge_bases_table.c.updated_at), _knowledge_bases_table.c.id)
            rows = await session.execute(stmt)
            return [KnowledgeIndexConfig(kb_id, config or {}) for kb_id, config in rows]
