# 封装会话元数据查询和更新。长流相关操作使用隔离的短数据库会话。

from datetime import datetime, timezone
from uuid import UUID

from sqlalchemy import delete, desc, select, update
from sqlalchemy.ext.asyncio import AsyncSession

from app.infra.database import open_session
from app.modules.runs.repository import RunAttempt

from .models import ChatThread


class ChatThreadRepository:
    """会话元数据表数据访问层（操作 conversation.threads）"""

    def __init__(self, session: AsyncSession) -> None:
        self.session = session

    # 按所有者、置顶时间与最后活跃时间组织会话侧栏。
    async def list_by_user(self, user_id: int) -> list[ChatThread]:
        """查询指定用户的全部会话，置顶会话优先按置顶时间倒序，其余按最后活跃时间倒序"""
        stmt = (
            select(ChatThread)
            .where(ChatThread.user_id == user_id)
            .order_by(desc(ChatThread.pinned_at).nulls_last(), desc(ChatThread.updated_at))
        )
        result = await self.session.execute(stmt)
        return list(result.scalars().all())

    # 在数据库查询中同时限定会话 ID 和用户 ID。
    async def get_owned(self, user_id: int, thread_id: UUID) -> ChatThread | None:
        """按 thread_id 与 user_id 联合校验归属权"""
        stmt = select(ChatThread).where(
            ChatThread.id == thread_id,
            ChatThread.user_id == user_id,
        )
        result = await self.session.execute(stmt)
        return result.scalar_one_or_none()

    async def create(
        self,
        user_id: int,
        title: str,
        *,
        title_source: str = "default",
    ) -> ChatThread:
        """为用户创建一条新会话元数据记录"""
        thread = ChatThread(user_id=user_id, title=title, title_source=title_source)
        self.session.add(thread)
        await self.session.commit()
        await self.session.refresh(thread)
        return thread

    async def rename(self, thread: ChatThread, title: str) -> ChatThread:
        """用户显式重命名会话：同步将 title_source 置为 'user'，防止后续被自动起标题覆盖"""
        thread.title = title
        thread.title_source = "user"
        thread.updated_at = datetime.now(timezone.utc)
        await self.session.commit()
        await self.session.refresh(thread)
        return thread

    async def set_pinned(self, thread: ChatThread, pinned: bool) -> ChatThread:
        """设置或取消置顶（不改动 updated_at，取消置顶后自然回到原活跃时间排序位置）"""
        thread.pinned_at = datetime.now(timezone.utc) if pinned else None
        await self.session.commit()
        await self.session.refresh(thread)
        return thread

    # 条件更新只作用于默认状态的标题，为并行的手动重命名保留优先权。
    async def apply_auto_title(self, user_id: int, thread_id: UUID, title: str) -> bool:
        """原子条件更新自动标题：仅当 title_source 仍为 'default' 时生效"""
        stmt = (
            update(ChatThread)
            .where(
                ChatThread.id == thread_id,
                ChatThread.user_id == user_id,
                ChatThread.title_source == "default",
            )
            .values(
                title=title,
                title_source="auto",
                updated_at=datetime.now(timezone.utc),
            )
        )
        result = await self.session.execute(stmt)
        await self.session.commit()
        return (result.rowcount or 0) > 0

    @classmethod
    async def apply_auto_title_isolated(
        cls,
        user_id: int,
        thread_id: UUID,
        title: str,
    ) -> bool:
        """脱离请求生命周期的后台短事务写入，避免与 SSE 请求并发共用同一 AsyncSession"""
        async with open_session() as session:
            return await cls(session).apply_auto_title(user_id, thread_id, title)

    # 归还独立连接前分离实体，使服务可读取已加载的元数据。
    @classmethod
    async def get_owned_isolated(cls, user_id: int, thread_id: UUID) -> ChatThread | None:
        """在独立短会话中校验会话归属并返回脱管实体，供 SSE 长连接前置校验及时释放连接池"""
        async with open_session() as session:
            thread = await cls(session).get_owned(user_id, thread_id)
            if thread is not None:
                session.expunge(thread)
            return thread

    # 使用短事务记录活跃时间，不将业务连接沿用到 SSE。
    @classmethod
    async def touch_isolated(cls, user_id: int, thread_id: UUID) -> None:
        """在独立短会话中刷新会话活跃时间并立即提交归还连接"""
        async with open_session() as session:
            stmt = (
                update(ChatThread)
                .where(ChatThread.id == thread_id, ChatThread.user_id == user_id)
                .values(updated_at=datetime.now(timezone.utc))
            )
            await session.execute(stmt)
            await session.commit()

    async def touch(self, thread: ChatThread) -> None:
        """刷新会话活跃时间并立即提交，避免 SSE 长连接期间事务挂起"""
        thread.updated_at = datetime.now(timezone.utc)
        await self.session.commit()

    async def delete(self, thread: ChatThread) -> None:
        """遵循逻辑外键规范：在同一事务内显式删除关联执行尝试与会话元数据。"""
        await self.session.execute(delete(RunAttempt).where(RunAttempt.thread_id == thread.id))
        await self.session.delete(thread)
        await self.session.commit()
