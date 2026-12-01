# 会话业务负责所有权、标题和活跃度。是否需要持久数据库会话取决于调用入口。

from uuid import UUID

from sqlalchemy.ext.asyncio import AsyncSession

from app.core.logging import get_logger

from .exceptions import ChatThreadNotFoundError
from .models import ChatThread
from .repository import ChatThreadRepository
from .schemas import ChatThreadItem, CreateThreadRequest, RenameThreadRequest

logger = get_logger(__name__)


class ChatThreadService:
    """管理会话元数据与归属。"""

    def __init__(self, session: AsyncSession | None = None) -> None:
        self.repo = ChatThreadRepository(session) if session is not None else None

    def _require_repo(self) -> ChatThreadRepository:
        if self.repo is None:
            raise RuntimeError("会话写入需要数据库会话")
        return self.repo

    @staticmethod
    def _to_item(thread: ChatThread) -> ChatThreadItem:
        return ChatThreadItem(
            thread_id=thread.id,
            title=thread.title,
            created_at=thread.created_at,
            updated_at=thread.updated_at,
        )

    # 若由长流调用，则用隔离的短会话完成所有权检查。
    async def require_owned(self, user_id: int, thread_id: UUID) -> ChatThread:
        """校验目标会话存在且归属当前用户，否则抛出 404"""
        if self.repo is None:
            thread = await ChatThreadRepository.get_owned_isolated(user_id, thread_id)
        else:
            thread = await self.repo.get_owned(user_id, thread_id)
        if thread is None:
            raise ChatThreadNotFoundError()
        return thread

    # 将最后活跃时间同步到侧栏排序来源。
    async def touch_thread(self, thread: ChatThread) -> None:
        if self.repo is None:
            await ChatThreadRepository.touch_isolated(thread.user_id, thread.id)
        else:
            await self.repo.touch(thread)

    # 在单独短事务中应用模型标题，避免与执行任务并发共用一个会话。
    async def apply_auto_title(self, user_id: int, thread_id: UUID, title: str) -> bool:
        """委托仓储在独立短事务中条件写入自动标题"""
        return await ChatThreadRepository.apply_auto_title_isolated(user_id, thread_id, title)

    async def list_threads(self, user_id: int) -> list[ChatThreadItem]:
        threads = await self._require_repo().list_by_user(user_id)
        return [self._to_item(t) for t in threads]

    # 根据是否传入标题标记来源，后续自动标题只允许覆盖系统默认标题。
    async def create_thread(self, user_id: int, request: CreateThreadRequest) -> ChatThreadItem:
        """创建新会话：未传 title 时为 default（允许首轮自动命名），显式传了 title 则标记为 user"""
        repo = self._require_repo()
        if request.title is not None:
            thread = await repo.create(user_id, request.title.strip(), title_source="user")
        else:
            thread = await repo.create(user_id, "新会话", title_source="default")
        logger.info(
            "创建新会话",
            user_id=user_id,
            thread_id=str(thread.id),
            title=thread.title,
            title_source=thread.title_source,
        )
        return self._to_item(thread)

    # 将更新请求绑定到当前用户拥有的会话。
    async def rename_thread(self, user_id: int, request: RenameThreadRequest) -> ChatThreadItem:
        thread = await self.require_owned(user_id, request.thread_id)
        updated = await self._require_repo().rename(thread, request.title.strip())
        logger.info(
            "用户重命名会话",
            user_id=user_id,
            thread_id=str(updated.id),
            title=updated.title,
        )
        return self._to_item(updated)

    # 持久化删除已经过上层归属检查的会话。
    async def delete_thread(self, thread: ChatThread) -> None:
        await self._require_repo().delete(thread)
        logger.info("删除会话", user_id=thread.user_id, thread_id=str(thread.id))
