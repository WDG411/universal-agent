from uuid import UUID

from sqlalchemy import Boolean, column, delete, select, table
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.config import settings
from app.infra.database import open_session

from .models import KnowledgeParentChunk

# 仅以轻量化 Table 声明关联启用开关，保持 app/rag 对业务模块的零反向依赖
_documents_table = table(
    "knowledge_documents",
    column("id"),
    column("enabled", Boolean),
    schema=settings.db.biz_schema,
)


class ParentChunkRepository:
    """RAG 父语义块仓储（操作 biz.knowledge_parent_chunks）"""

    def __init__(self, session: AsyncSession) -> None:
        self.session = session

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

    async def query_enabled_by_ids(
        self,
        user_id: int,
        parent_ids: list[UUID],
    ) -> list[KnowledgeParentChunk]:
        """批量回表查询处于启用状态（document.enabled=TRUE）的完整父块"""
        if not parent_ids:
            return []

        stmt = (
            select(KnowledgeParentChunk)
            .join(_documents_table, _documents_table.c.id == KnowledgeParentChunk.doc_id)
            .where(
                KnowledgeParentChunk.user_id == user_id,
                KnowledgeParentChunk.id.in_(parent_ids),
                _documents_table.c.enabled.is_(True),
            )
        )
        result = await self.session.scalars(stmt)
        return list(result.all())

    @classmethod
    async def fetch_enabled_isolated(
        cls,
        user_id: int,
        parent_ids: list[UUID],
    ) -> list[KnowledgeParentChunk]:
        """独立短会话查询接口，供 Agent 工具层安全回查父块，不与长流复用请求 Session"""
        async with open_session() as session:
            return await cls(session).query_enabled_by_ids(user_id, parent_ids)
