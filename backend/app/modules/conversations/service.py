from typing import Any
from collections.abc import Awaitable, Callable
# 会话业务负责所有权、标题、置顶和活跃度。是否需要持久数据库会话取决于调用入口。

from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from sqlalchemy.ext.asyncio import AsyncSession  # 为异步数据库会话标注类型。

from app.core.logging import get_logger  # 获取结构化日志器。

from .exceptions import ChatThreadNotFoundError  # 引入 ChatThreadNotFoundError，供下文使用。
from .models import ChatThread  # 引入 ChatThread，供下文使用。
from .repository import ChatThreadRepository  # 引入 ChatThreadRepository，供下文使用。
# 引入供本文件共用的 ChatThreadItem、CreateThreadRequest、PinThreadRequest、RenameThreadRequest。
from .schemas import ChatThreadItem, CreateThreadRequest, PinThreadRequest, RenameThreadRequest

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。


class ChatThreadService:  # 定义 ChatThreadService 的数据结构与行为。
    """管理会话元数据与归属。"""

    def __init__(self, session: AsyncSession | None = None) -> None:  # 初始化实例持有的依赖与内部状态。
        self.repo = ChatThreadRepository(session) if session is not None else None  # 按当前条件为self.repo选择对应值。

    def _require_repo(self) -> ChatThreadRepository:  # 声明 _require_repo 入口，具体输入和返回值由签名约束。
        if self.repo is None:  # 仅当条件成立时执行：当前实例的 repo指向空值。
            raise RuntimeError("会话写入需要数据库会话")  # 抛出创建 RuntimeError 实例，交由上层处理。
        return self.repo  # 返回当前实例的 repo。

    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    def _to_item(thread: ChatThread) -> ChatThreadItem:  # 声明 _to_item 入口，具体输入和返回值由签名约束。
        return ChatThreadItem(  # 返回创建 ChatThreadItem 实例。
            thread_id=thread.id,  # 提供会话 ID。
            title=thread.title,  # 提供展示标题。
            is_pinned=thread.pinned_at is not None,
            pinned_at=thread.pinned_at,
            created_at=thread.created_at,  # 为调用传入 created_at。
            updated_at=thread.updated_at,  # 为调用传入 updated_at。
        )  # 结束 ChatThreadItem 的参数列表。

    # 若由长流调用，则用隔离的短会话完成所有权检查。
    async def require_owned(self, user_id: int, thread_id: UUID) -> ChatThread:  # 若由长流调用，则用隔离的短会话完成所有权检查。
        """校验目标会话存在且归属当前用户，否则抛出 404"""
        if self.repo is None:  # 仅当条件成立时执行：当前实例的 repo指向空值。
            thread = await ChatThreadRepository.get_owned_isolated(user_id, thread_id)  # 等待读取 owned_isolated，结果存入会话记录。
        else:  # 处理前述条件未命中的分支。
            thread = await self.repo.get_owned(user_id, thread_id)  # 等待读取 owned，结果存入会话记录。
        if thread is None:  # 仅当条件成立时执行：会话记录指向空值。
            raise ChatThreadNotFoundError()  # 抛出创建 ChatThreadNotFoundError 实例，交由上层处理。
        return thread  # 返回会话记录。

    # 将最后活跃时间同步到侧栏排序来源。
    async def touch_thread(self, thread: ChatThread) -> None:  # 将最后活跃时间同步到侧栏排序来源。
        if self.repo is None:  # 仅当条件成立时执行：当前实例的 repo指向空值。
            await ChatThreadRepository.touch_isolated(thread.user_id, thread.id)  # 等待touch_isolated 的结果完成。
        else:  # 处理前述条件未命中的分支。
            await self.repo.touch(thread)  # 等待touch 的结果完成。

    # 在单独短事务中应用模型标题，避免与执行任务并发共用一个会话。
    async def apply_auto_title(self, user_id: int, thread_id: UUID, title: str) -> bool:  # 在单独短事务中应用模型标题，避免与执行任务并发共用一个会话。
        """委托仓储在独立短事务中条件写入自动标题"""
        return await ChatThreadRepository.apply_auto_title_isolated(user_id, thread_id, title)  # 返回等待apply_auto_title_isolated 的结果。

    async def list_threads(self, user_id: int) -> list[ChatThreadItem]:  # 声明异步 list_threads 入口，具体输入和返回值由签名约束。
        threads = await self._require_repo().list_by_user(user_id)  # 等待list_by_user 的结果，结果存入threads。
        return [self._to_item(t) for t in threads]  # 返回逐项生成的列表。

    # 根据是否传入标题标记来源，后续自动标题只允许覆盖系统默认标题。
    async def create_thread(self, user_id: int, request: CreateThreadRequest) -> ChatThreadItem:  # 根据是否传入标题标记来源，后续自动标题只允许覆盖系统默认标题。
        """创建新会话：未传 title 时为 default（允许首轮自动命名），显式传了 title 则标记为 user"""
        repo = self._require_repo()  # _require_repo 的结果，结果存入repo。
        if request.title is not None:  # 仅当条件成立时执行：展示标题不指向空值。
            thread = await repo.create(user_id, request.title.strip(), title_source="user")  # 等待create 的结果，结果存入会话记录。
        else:  # 处理前述条件未命中的分支。
            thread = await repo.create(user_id, "新会话", title_source="default")  # 等待create 的结果，结果存入会话记录。
        logger.info(  # 记录关键运行进展。
            "创建新会话",  # 提供当前调用所需的文本或标识。
            user_id=user_id,  # 提供账户 ID。
            thread_id=str(thread.id),  # 提供会话 ID。
            title=thread.title,  # 提供展示标题。
            title_source=thread.title_source,  # 为调用传入 title_source。
        )  # 结束参数声明，进入函数体。
        return self._to_item(thread)  # 返回_to_item 的结果。

    # 将更新请求绑定到当前用户拥有的会话。
    async def rename_thread(self, user_id: int, request: RenameThreadRequest) -> ChatThreadItem:  # 将更新请求绑定到当前用户拥有的会话。
        thread = await self.require_owned(user_id, request.thread_id)  # 等待require_owned 的结果，结果存入会话记录。
        updated = await self._require_repo().rename(thread, request.title.strip())  # 等待rename 的结果，结果存入updated。
        logger.info(  # 记录关键运行进展。
            "用户重命名会话",  # 提供当前调用所需的文本或标识。
            user_id=user_id,  # 提供账户 ID。
            thread_id=str(updated.id),  # 提供会话 ID。
            title=updated.title,  # 提供展示标题。
        )  # 结束参数声明，进入函数体。
        return self._to_item(updated)  # 返回_to_item 的结果。

    async def pin_thread(self, user_id: int, request: PinThreadRequest) -> ChatThreadItem:
        """置顶或取消置顶当前用户拥有的会话"""
        thread = await self.require_owned(user_id, request.thread_id)
        updated = await self._require_repo().set_pinned(thread, request.pinned)
        logger.info(
            "更新会话置顶状态",
            user_id=user_id,
            thread_id=str(updated.id),
            pinned=request.pinned,
        )
        return self._to_item(updated)

    # 持久化删除已经过上层归属检查的会话。
    async def delete_thread(self, thread: ChatThread) -> None:  # 持久化删除已经过上层归属检查的会话。
        await self._require_repo().delete(thread)  # 等待按指定条件移除记录完成。
        logger.info("删除会话", user_id=thread.user_id, thread_id=str(thread.id))  # 记录关键运行进展。

    async def delete_thread_with_checkpoints(
        self,
        user_id: int,
        thread_id: UUID,
        *,
        gate: Any,
        delete_checkpoints: Callable[[str], Awaitable[None]],
    ) -> None:
        """持锁先提交业务会话删除，再清理图检查点；若检查点清理暂遇异常，由后台孤儿检查点维护任务重试回收。"""
        thread = await self.require_owned(user_id, thread_id)
        async with gate.reserve(thread.id) as lease:
            if hasattr(lease, "ensure_valid"):
                lease.ensure_valid()
            await self.delete_thread(thread)
            try:
                await delete_checkpoints(str(thread.id))
            except Exception:
                logger.warning(
                    "会话已删除，但清理图检查点失败，将由孤儿检查点维护任务重试",
                    user_id=user_id,
                    thread_id=str(thread.id),
                    exc_info=True,
                )
