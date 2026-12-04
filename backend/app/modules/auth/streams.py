# 跨进程感知登录会话撤销。已经建立的 SSE 通过 sid 独立监听。

import asyncio  # 管理监听、授权检查和有界流转发。
from collections.abc import AsyncGenerator, Callable, Iterator
from contextlib import aclosing, contextmanager  # 释放流与订阅。
from typing import TypeVar
from uuid import UUID  # 使用已签发的会话标识。

from anyio import move_on_after  # 保证取消后仍可在有界时间内回收子任务。
from psycopg import AsyncConnection  # 保持 PostgreSQL 通知订阅。

from app.core.config import settings  # 使用现有 PostgreSQL 连接配置。
from app.core.logging import get_logger  # 记录监听异常。
from app.infra.database import open_session  # 周期性校验只用短连接。

from .sessions import AccessIdentity, REVOCATION_CHANNEL, authorized_user  # 和普通请求采用同一授权来源。

logger = get_logger(__name__)  # SSE 撤销监听日志。
_RECHECK_SECONDS = 10  # 通知丢失、会话自然到期或账号禁用时从持久库兜底。
T = TypeVar("T")


class SessionRevocations:  # 每个 API 进程持有自己的 sid 到连接映射。
    def __init__(self) -> None:  # 空进程尚无 SSE。
        self._subscriptions: dict[UUID, set[asyncio.Event]] = {}  # 同一登录会话可打开多个连接。

    @contextmanager  # 随当前 SSE 生命周期释放订阅。
    def subscribe(self, sid: UUID) -> Iterator[asyncio.Event]:  # 在开始转发前注册撤销。
        event = asyncio.Event()  # 每条连接独立接收。
        subscribers = self._subscriptions.setdefault(sid, set())  # 关联到同一个会话。
        subscribers.add(event)  # 注册订阅。
        try:  # 确保正常结束和错误路径都会解除注册。
            yield event  # 提供等待标志。
        finally:  # 连接断开即撤销订阅。
            subscribers.discard(event)  # 清除当前连接。
            if not subscribers:  # 尽早释放无连接的会话集合。
                self._subscriptions.pop(sid, None)  # 防止映射累积。

    async def listen(self) -> None:  # 所有 API 副本收到同一事务通知。
        while True:  # 临时断连后重新订阅。
            try:  # 使用独立通知连接。
                async with await AsyncConnection.connect(  # 保持通知会话直到关闭。
                    settings.db.checkpoint_url, autocommit=True, connect_timeout=5,  # LISTEN 立即生效。
                ) as connection:  # 停机会关闭物理连接。
                    await connection.execute(f"LISTEN {REVOCATION_CHANNEL}")  # 通道由应用固定。
                    async for notice in connection.notifies():  # 读取已提交的撤销。
                        try:  # 过滤无法解码的载荷。
                            sid = UUID(notice.payload)  # 转换为内部会话 ID。
                        except ValueError:  # 非 UUID 通知不能影响真实连接。
                            continue  # 保持监听其他撤销。
                        for subscriber in self._subscriptions.get(sid, ()):  # 只选择关联 SSE。
                            subscriber.set()  # 立即唤醒。
            except Exception:  # 监听缺失时连接定期回源。
                logger.warning("会话撤销监听中断", exc_info=True)  # 记录断线。
                await asyncio.sleep(2)  # 避免故障时频繁重连。


async def _is_authorized(identity: AccessIdentity) -> bool:  # 按持久会话状态判定流的资格。
    try:  # 数据库查询只占用短连接。
        async with open_session() as session:  # 为本次校验单独取用连接。
            return await authorized_user(session, identity) is not None  # 与普通业务请求同一规则。
    except Exception:  # 授权基础设施异常时停止向连接传输受保护数据。
        logger.warning("流式会话校验失败", session_id=str(identity.sid), exc_info=True)  # 便于定位异常。
        return False  # 关闭连接后可重新鉴权。


async def _wait_for_revocation(identity: AccessIdentity, signal: asyncio.Event) -> None:  # 接收撤销通知并定期复核。
    while not signal.is_set():  # 收到真实撤销时立即结束。
        try:  # 不跨周期持有业务连接。
            await asyncio.wait_for(signal.wait(), _RECHECK_SECONDS)  # 正常情况下由通知唤醒。
        except TimeoutError:  # 捕获通知丢失、会话到期或账号禁用。
            if not await _is_authorized(identity):  # 回源仍然有效才继续流式输出。
                return  # 停止转发。


async def guarded_stream(  # 从开始到关闭都能感知会话撤销。
    source: AsyncGenerator[T, None], identity: AccessIdentity, revocations: SessionRevocations,  # 传入连接来源与已验证身份。
    *, on_revoked: Callable[[], None] | None = None,
) -> AsyncGenerator[T, None]:  # 保留原流的消息协议。
    frames: asyncio.Queue[T] = asyncio.Queue(maxsize=1)  # 对慢客户端保持背压。

    async def forward() -> None:  # 全程在同一个任务消费源生成器。
        async with aclosing(source):  # 取消后关闭底层 LangGraph 或知识库订阅。
            async for item in source:  # 将事件转给 HTTP 迭代器。
                await frames.put(item)  # 只预取一个帧。

    with revocations.subscribe(identity.sid) as signal:  # 订阅后复核，覆盖开流前的撤销间隙。
        if not await _is_authorized(identity) or signal.is_set():  # 避免在校验前启动模型或知识库订阅。
            await source.aclose()  # 关闭未开始的源。
            if on_revoked is not None:
                on_revoked()
            return  # 首帧尚未发送，安全退出。
        watcher = asyncio.create_task(_wait_for_revocation(identity, signal))  # 独立等待授权失效。
        producer = asyncio.create_task(forward())  # 在稳定任务上下文中运行应用逻辑。
        receive: asyncio.Task[T] | None = None  # 管理关闭时可能挂起的队列读取。
        try:  # 撤销、生产者结束或下一帧都会唤醒 HTTP 转发。
            while not signal.is_set() and not watcher.done():  # 撤销优先于积压的帧。
                if not frames.empty():  # 一次只取已经到达的消息。
                    yield frames.get_nowait()  # 避免生产者与队列读取的关闭竞争。
                    continue  # 回到撤销检查点。
                if producer.done():  # 生产结束且队列已经消费完。
                    await producer  # 保留源迭代器的错误语义。
                    return  # 正常关闭空流。
                receive = asyncio.create_task(frames.get())  # 等待下一条消息。
                await asyncio.wait((producer, watcher, receive), return_when=asyncio.FIRST_COMPLETED)  # 任一进展可唤醒。
                if receive.done() and not watcher.done() and not signal.is_set():  # 只转发仍被授权的帧。
                    yield receive.result()  # 输出已收到的事件。
                elif not receive.done():  # 生产者结束或撤销发生时没有可读帧。
                    receive.cancel()  # 回收未读取消息的协程。
                    await asyncio.gather(receive, return_exceptions=True)  # 消费取消结果。
                receive = None  # 当前没有遗留读任务。
            if on_revoked is not None:
                on_revoked()
        finally:  # 连接断开和授权撤销都回收图和订阅。
            tasks = (producer, watcher) if receive is None else (producer, watcher, receive)  # 收拢仍需关闭的任务。
            for task in tasks:  # 先通知所有子任务退出。
                task.cancel()  # 撤销产生的取消由应用层资源管理器处理。
            with move_on_after(3, shield=True):  # 客户端断开时给底层执行写入取消状态的机会。
                await asyncio.gather(*tasks, return_exceptions=True)  # 等待连接和迭代器释放。
