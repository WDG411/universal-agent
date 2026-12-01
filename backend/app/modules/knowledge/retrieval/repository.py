# 使用同一 SQL 查询核对文档状态和归属，并为命中的父块补齐来源信息。

from collections.abc import Sequence  # 引入 Sequence，供下文使用。
from dataclasses import dataclass  # 引入 dataclass，供下文使用。
from typing import Any  # 引入 Any，供下文使用。
from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from sqlalchemy import case, delete, desc, select  # 按指定条件移除记录，并构建数据库查询。
from sqlalchemy.ext.asyncio import AsyncSession  # 为异步数据库会话标注类型。

from app.infra.database import open_session  # 打开独立的短生命周期会话。

from ..chunk_models import KnowledgeParentChunk  # 引入 KnowledgeParentChunk，供下文使用。
from ..models import KnowledgeBase, KnowledgeDocument  # 引入供本文件共用的 KnowledgeBase、KnowledgeDocument。


@dataclass(frozen=True, slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class KnowledgeIndexConfig:  # 定义 KnowledgeIndexConfig 的数据结构与行为。
    kb_id: UUID  # 声明知识库 ID的类型约束。
    config: dict[str, Any]  # 声明执行配置的类型约束。
    embedding_model: str  # 声明索引向量模型的类型约束。


@dataclass(frozen=True, slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class RetrievedParent:  # 定义 RetrievedParent 的数据结构与行为。
    """召回返回的父块投影，来源字段由关联文档提供。"""

    id: UUID  # 声明id的类型约束。
    kb_id: UUID  # 声明知识库 ID的类型约束。
    doc_id: UUID  # 声明文档 ID的类型约束。
    file_name: str  # 声明用户原始文件名的类型约束。
    section_path: list[str]  # 声明章节层级的类型约束。
    content: str  # 声明正文内容的类型约束。


class ParentChunkRepository:  # 定义 ParentChunkRepository 的数据结构与行为。
    def __init__(self, session: AsyncSession) -> None:  # 初始化实例持有的依赖与内部状态。
        self.session = session  # 设置self.session。

    # 替换单文档父块，提交交给负责文档状态的事务。
    async def replace_for_document(self, doc_id: UUID, chunks: list[KnowledgeParentChunk]) -> None:  # 替换单文档父块，提交交给负责文档状态的事务。
        await self.session.execute(delete(KnowledgeParentChunk).where(KnowledgeParentChunk.doc_id == doc_id))  # 等待execute 的结果完成。
        self.session.add_all(chunks)  # 调用 add_all 处理当前值。

    # 文档 ID 提供完整归属。向量留下的孤儿命中无法通过这次回表。
    @classmethod  # 由 classmethod 为下方定义注册运行行为。
    # 声明异步 fetch_enabled_isolated 入口，具体输入和返回值由签名约束。
    async def fetch_enabled_isolated(cls, user_id: int, parent_ids: list[UUID]) -> list[RetrievedParent]:
        if not parent_ids:  # 仅当条件成立时执行：未满足parent_ids。
            return []  # 返回有序列表。
        async with open_session() as session:  # 在受控上下文中打开独立的短生命周期会话，退出时自动清理。
            rows = await session.execute(  # 等待execute 的结果，结果存入rows。
                select(  # 使用select作为当前表达式的输入。
                    KnowledgeParentChunk.id, KnowledgeDocument.kb_id, KnowledgeParentChunk.doc_id,  # 使用KnowledgeDocument作为当前表达式的输入。
                    # 使用KnowledgeDocument作为当前表达式的输入。
                    KnowledgeDocument.file_name, KnowledgeParentChunk.section_path, KnowledgeParentChunk.content,
                )  # 结束 select 的参数列表。
                .join(KnowledgeDocument, KnowledgeDocument.id == KnowledgeParentChunk.doc_id)  # 使用KnowledgeDocument作为当前表达式的输入。
                .where(  # 使用用指定分隔符拼接内容的 where作为当前表达式的输入。
                    KnowledgeDocument.user_id == user_id,  # 使用账户 ID作为当前表达式的输入。
                    KnowledgeParentChunk.id.in_(parent_ids),  # 使用parent_ids作为当前表达式的输入。
                    KnowledgeDocument.enabled.is_(True),  # 使用固定值明确本项参数。
                    KnowledgeDocument.status == "ready",  # 附加这行文字到当前模板或固定值。
                )  # 结束 select(KnowledgeParentChunk.id, KnowledgeDocument.kb_id, KnowledgeParentChunk.…。
            )  # 结束 session.execute 的参数列表。
            return [RetrievedParent(*row) for row in rows]  # 返回逐项生成的列表。

    # 挂载顺序决定默认策略；未挂载时以最近更新的库为首选。
    @classmethod  # 由 classmethod 为下方定义注册运行行为。
    async def fetch_scoped_configs(  # 声明异步 fetch_scoped_configs 入口，具体输入和返回值由签名约束。
        cls, user_id: int, kb_ids: Sequence[UUID] | None,  # 接收参数 cls，类型由签名约束。
    ) -> list[KnowledgeIndexConfig]:  # 使用list作为当前表达式的输入。
        async with open_session() as session:  # 在受控上下文中打开独立的短生命周期会话，退出时自动清理。
            stmt = select(KnowledgeBase.id, KnowledgeBase.config, KnowledgeBase.embedding_model).where(  # where 的结果，结果存入stmt。
                KnowledgeBase.user_id == user_id,  # 使用账户 ID作为当前表达式的输入。
            )  # 结束 select(KnowledgeBase.id, KnowledgeBase.config, KnowledgeBase.embedding_model).…。
            if kb_ids:  # 仅当条件成立时执行：知识库 ID 列表。
                order = case(  # case 的结果，结果存入order。
                    {kb_id: position for position, kb_id in enumerate(dict.fromkeys(kb_ids))},  # 使用dict作为当前表达式的输入。
                    value=KnowledgeBase.id,  # 为调用传入 value。
                )  # 结束 case 的参数列表。
                stmt = stmt.where(KnowledgeBase.id.in_(list(kb_ids))).order_by(order)  # order_by 的结果，结果存入stmt。
            else:  # 处理前述条件未命中的分支。
                stmt = stmt.order_by(desc(KnowledgeBase.updated_at), KnowledgeBase.id)  # order_by 的结果，结果存入stmt。
            return [KnowledgeIndexConfig(*row) for row in await session.execute(stmt)]  # 返回逐项生成的列表。
