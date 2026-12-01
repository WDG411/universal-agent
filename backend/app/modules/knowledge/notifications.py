# 使用 PostgreSQL LISTEN/NOTIFY 在入库事务和 SSE 订阅之间传递变更信号。客户端随后重新查询最新快照。

import asyncio  # 使用 Python 异步任务与事件循环。
from collections.abc import Iterator  # 引入 Iterator，供下文使用。
from contextlib import contextmanager  # 引入 contextmanager，供下文使用。

from psycopg import AsyncConnection  # 引入 AsyncConnection，供下文使用。
from sqlalchemy import text  # 引入 text，供下文使用。
from sqlalchemy.ext.asyncio import AsyncSession  # 为异步数据库会话标注类型。

from app.core.config import settings  # 引入 settings，供下文使用。
from app.core.logging import get_logger  # 获取结构化日志器。

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。
_CHANNEL = "knowledge_ingestion_changed"  # 用户级文档列表通知。
INGESTION_QUEUE_CHANNEL = "knowledge_ingestion_queued"  # 可领任务产生时唤醒 Worker。


async def notify_ingestion_queued(session: AsyncSession) -> None:  # 在任务写入事务中登记唤醒信号。
    await session.execute(text("SELECT pg_notify(:channel, '')"), {"channel": INGESTION_QUEUE_CHANNEL})  # 事务提交才广播。


# 向数据库通知通道写入拥有者标识。提交成功后监听方才会收到消息。
async def notify_ingestion_change(session: AsyncSession, user_id: int) -> None:  # 向数据库通知通道写入拥有者标识。提交成功后监听方才会收到消息。
    """通知随事务提交送达，载荷仅用于路由到对应用户。"""
    await session.execute(  # 等待execute 的结果完成。
        text("SELECT pg_notify(:channel, :owner)"),  # 使用text作为当前表达式的输入。
        {"channel": _CHANNEL, "owner": str(user_id)},  # 使用str作为当前表达式的输入。
    )  # 结束 session.execute 的参数列表。


class KnowledgeNotifications:  # 接收数据库通知并广播给用户范围内的订阅。
    """每个 API 进程用一条 PostgreSQL 连接监听，合并同一订阅的重复通知。"""

    def __init__(self) -> None:  # 初始化实例持有的依赖与内部状态。
        self._subscriptions: dict[int, set[asyncio.Event]] = {}  # 设置self._subscriptions并声明其类型。

    # 为当前用户登记一个事件对象，断开时移除登记。
    @contextmanager  # 由 contextmanager 为下方定义注册运行行为。
    def subscribe(self, user_id: int) -> Iterator[asyncio.Event]:  # 声明 subscribe 入口，具体输入和返回值由签名约束。
        pending = asyncio.Event()  # 创建 Event 实例，结果存入尚未处理的中断。
        subscribers = self._subscriptions.setdefault(user_id, set())  # 用缺省值初始化映射键，结果存入subscribers。
        subscribers.add(pending)  # 把当前对象纳入会话或集合。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            yield pending  # 向上游逐条交付产生的数据或事件。
        finally:  # 无论任务成功、异常或取消，都执行资源收尾。
            subscribers.remove(pending)  # 调用 remove 处理当前值。
            if not subscribers:  # 仅当条件成立时执行：未满足subscribers。
                del self._subscriptions[user_id]  # 补全当前多行表达式的组成项。

    # 收到信号时只唤醒同一用户的订阅。连接失败后重连并提示客户端补读。
    async def listen(self) -> None:  # 收到信号时只唤醒同一用户的订阅。连接失败后重连并提示客户端补读。
        while True:  # 继续迭代，直到条件变化：真。
            try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
                async with await AsyncConnection.connect(  # 在受控上下文中等待connect 的结果，退出时自动清理。
                    settings.db.checkpoint_url, autocommit=True, connect_timeout=5,  # 为调用传入 autocommit。
                ) as connection:  # 使用数据库连接作为当前表达式的输入。
                    await connection.execute(f"LISTEN {_CHANNEL}")  # 等待execute 的结果完成。
                    # 初次连上或重连后，现有订阅需要读取一次最新快照。
                    for subscribers in self._subscriptions.values():  # 逐项处理values 的结果中的 subscribers。
                        for pending in subscribers:  # 逐项处理subscribers中的 尚未处理的中断。
                            pending.set()  # 设置标志或创建去重集合。
                    async for notice in connection.notifies():  # 逐项处理notifies 的结果中的 notice。
                        # 仅当条件成立时执行：isascii 的结果且isdecimal 的结果且统计元素数量最多为20。
                        if notice.payload.isascii() and notice.payload.isdecimal() and len(notice.payload) <= 20:
                            for pending in self._subscriptions.get(int(notice.payload), ()):  # 逐项处理查找指定键并允许按默认值处理缺失中的 尚未处理的中断。
                                pending.set()  # 设置标志或创建去重集合。
            except Exception:  # 捕获Exception并进入恢复或响应处理。
                logger.exception("知识库通知连接中断")  # 记录异常及调用栈。
            await asyncio.sleep(2)  # 等待让出事件循环并等待完成。
