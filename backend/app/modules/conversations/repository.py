# 封装会话元数据查询和更新。长流相关操作使用隔离的短数据库会话。

from datetime import datetime, timezone  # 读取或表示带时间信息的业务值。
from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from sqlalchemy import desc, select, update  # 构建数据库查询。
from sqlalchemy.ext.asyncio import AsyncSession  # 为异步数据库会话标注类型。

from app.infra.database import open_session  # 打开独立的短生命周期会话。

from .models import ChatThread  # 引入 ChatThread，供下文使用。


class ChatThreadRepository:  # 定义 ChatThreadRepository 的数据结构与行为。
    """会话元数据表数据访问层（操作 conversation.threads）"""

    def __init__(self, session: AsyncSession) -> None:  # 初始化实例持有的依赖与内部状态。
        self.session = session  # 设置self.session。

    # 按所有者和最后活跃时间组织会话侧栏。
    async def list_by_user(self, user_id: int) -> list[ChatThread]:  # 按所有者和最后活跃时间组织会话侧栏。
        """查询指定用户的全部会话，按最后活跃时间倒序排列"""
        stmt = (  # order_by 的结果，结果存入stmt。
            select(ChatThread)  # 使用select作为当前表达式的输入。
            .where(ChatThread.user_id == user_id)  # 使用账户 ID作为当前表达式的输入。
            .order_by(desc(ChatThread.updated_at))  # 使用desc作为当前表达式的输入。
        )  # 结束参数声明，进入函数体。
        result = await self.session.execute(stmt)  # 等待execute 的结果，结果存入result。
        return list(result.scalars().all())  # 返回展开为列表。

    # 在数据库查询中同时限定会话 ID 和用户 ID。
    async def get_owned(self, user_id: int, thread_id: UUID) -> ChatThread | None:  # 在数据库查询中同时限定会话 ID 和用户 ID。
        """按 thread_id 与 user_id 联合校验归属权"""
        stmt = select(ChatThread).where(  # where 的结果，结果存入stmt。
            ChatThread.id == thread_id,  # 使用会话 ID作为当前表达式的输入。
            ChatThread.user_id == user_id,  # 使用账户 ID作为当前表达式的输入。
        )  # 结束 select(ChatThread).where 的参数列表。
        result = await self.session.execute(stmt)  # 等待execute 的结果，结果存入result。
        return result.scalar_one_or_none()  # 返回scalar_one_or_none 的结果。

    async def create(  # 声明异步 create 入口，具体输入和返回值由签名约束。
        self,  # 由 Python 传入当前实例。
        user_id: int,  # 传入账户 ID。
        title: str,  # 传入展示标题。
        *,  # 后续参数只能按名称传入。
        title_source: str = "default",  # 接收参数 title_source，类型由签名约束。
    ) -> ChatThread:  # 使用ChatThread作为当前表达式的输入。
        """为用户创建一条新会话元数据记录"""
        thread = ChatThread(user_id=user_id, title=title, title_source=title_source)  # 创建 ChatThread 实例，结果存入会话记录。
        self.session.add(thread)  # 把当前对象纳入会话或集合。
        await self.session.commit()  # 等待提交事务并持久化操作完成。
        await self.session.refresh(thread)  # 等待refresh 的结果完成。
        return thread  # 返回会话记录。

    async def rename(self, thread: ChatThread, title: str) -> ChatThread:  # 声明异步 rename 入口，具体输入和返回值由签名约束。
        """用户显式重命名会话：同步将 title_source 置为 'user'，防止后续被自动起标题覆盖"""
        thread.title = title  # 设置thread.title。
        thread.title_source = "user"  # 设置thread.title_source。
        thread.updated_at = datetime.now(timezone.utc)  # now 的结果，结果存入thread.updated_at。
        await self.session.commit()  # 等待提交事务并持久化操作完成。
        await self.session.refresh(thread)  # 等待refresh 的结果完成。
        return thread  # 返回会话记录。

    # 条件更新只作用于默认状态的标题，为并行的手动重命名保留优先权。
    async def apply_auto_title(self, user_id: int, thread_id: UUID, title: str) -> bool:  # 条件更新只作用于默认状态的标题，为并行的手动重命名保留优先权。
        """原子条件更新自动标题：仅当 title_source 仍为 'default' 时生效"""
        stmt = (  # values 的结果，结果存入stmt。
            update(ChatThread)  # 使用update作为当前表达式的输入。
            .where(  # 使用update 的结果的 where作为当前表达式的输入。
                ChatThread.id == thread_id,  # 使用会话 ID作为当前表达式的输入。
                ChatThread.user_id == user_id,  # 使用账户 ID作为当前表达式的输入。
                ChatThread.title_source == "default",  # 附加这行文字到当前模板或固定值。
            )  # 结束 update(ChatThread).where 的参数列表。
            .values(  # 使用where 的结果的 values作为当前表达式的输入。
                title=title,  # 提供展示标题。
                title_source="auto",  # 为调用传入 title_source。
                updated_at=datetime.now(timezone.utc),  # 为调用传入 updated_at。
            )  # 结束 update(ChatThread).where(ChatThread.id == thread_id, ChatThread.user_id == use…。
        )  # 结束参数声明，进入函数体。
        result = await self.session.execute(stmt)  # 等待execute 的结果，结果存入result。
        await self.session.commit()  # 等待提交事务并持久化操作完成。
        return (result.rowcount or 0) > 0  # 返回result的 rowcount或0大于0。

    @classmethod  # 由 classmethod 为下方定义注册运行行为。
    async def apply_auto_title_isolated(  # 声明异步 apply_auto_title_isolated 入口，具体输入和返回值由签名约束。
        cls,  # 接收参数 cls，类型由签名约束。
        user_id: int,  # 传入账户 ID。
        thread_id: UUID,  # 传入会话 ID。
        title: str,  # 传入展示标题。
    ) -> bool:  # 使用bool作为当前表达式的输入。
        """脱离请求生命周期的后台短事务写入，避免与 SSE 请求并发共用同一 AsyncSession"""
        async with open_session() as session:  # 在受控上下文中打开独立的短生命周期会话，退出时自动清理。
            return await cls(session).apply_auto_title(user_id, thread_id, title)  # 返回等待apply_auto_title 的结果。

    # 归还独立连接前分离实体，使服务可读取已加载的元数据。
    @classmethod  # 由 classmethod 为下方定义注册运行行为。
    async def get_owned_isolated(cls, user_id: int, thread_id: UUID) -> ChatThread | None:  # 声明异步 get_owned_isolated 入口，具体输入和返回值由签名约束。
        """在独立短会话中校验会话归属并返回脱管实体，供 SSE 长连接前置校验及时释放连接池"""
        async with open_session() as session:  # 在受控上下文中打开独立的短生命周期会话，退出时自动清理。
            thread = await cls(session).get_owned(user_id, thread_id)  # 等待读取 owned，结果存入会话记录。
            if thread is not None:  # 仅当条件成立时执行：会话记录不指向空值。
                session.expunge(thread)  # 调用 expunge 处理当前值。
            return thread  # 返回会话记录。

    # 使用短事务记录活跃时间，不将业务连接沿用到 SSE。
    @classmethod  # 由 classmethod 为下方定义注册运行行为。
    async def touch_isolated(cls, user_id: int, thread_id: UUID) -> None:  # 声明异步 touch_isolated 入口，具体输入和返回值由签名约束。
        """在独立短会话中刷新会话活跃时间并立即提交归还连接"""
        async with open_session() as session:  # 在受控上下文中打开独立的短生命周期会话，退出时自动清理。
            stmt = (  # values 的结果，结果存入stmt。
                update(ChatThread)  # 使用update作为当前表达式的输入。
                .where(ChatThread.id == thread_id, ChatThread.user_id == user_id)  # 使用账户 ID作为当前表达式的输入。
                .values(updated_at=datetime.now(timezone.utc))  # 为调用传入 updated_at。
            )  # 上下文全部进入后执行下面的步骤。
            await session.execute(stmt)  # 等待execute 的结果完成。
            await session.commit()  # 等待提交事务并持久化操作完成。

    async def touch(self, thread: ChatThread) -> None:  # 声明异步 touch 入口，具体输入和返回值由签名约束。
        """刷新会话活跃时间并立即提交，避免 SSE 长连接期间事务挂起"""
        thread.updated_at = datetime.now(timezone.utc)  # now 的结果，结果存入thread.updated_at。
        await self.session.commit()  # 等待提交事务并持久化操作完成。

    async def delete(self, thread: ChatThread) -> None:  # 按指定条件移除记录。
        """从业务表中删除会话元数据记录"""
        await self.session.delete(thread)  # 等待按指定条件移除记录完成。
        await self.session.commit()  # 等待提交事务并持久化操作完成。
