# 异步事件代理抽象（EventBroker）、基于 aio-pika 的生产级 RabbitMqBroker（懒加载依赖）与确定性单测用的 InMemoryEventBroker。

from __future__ import annotations

import asyncio
from collections.abc import Awaitable, Callable
from dataclasses import dataclass, field
import json
from typing import Any, Protocol, runtime_checkable

from app.core.logging import get_logger

from .topology import (
    AE_EXCHANGE,
    BUSINESS_QUEUES,
    DLQ_QUEUE,
    DLQ_ROUTING_KEY,
    DLX_EXCHANGE,
    EVENTS_EXCHANGE,
    RETRY_EXCHANGE,
    RETRY_LEVELS,
    get_queue_prefetch_count,
    select_retry_routing_key,
    topic_matches,
)

logger = get_logger(__name__)

_STRIPPED_FORWARD_HEADERS = frozenset({"cc", "bcc", "x-death"})


def sanitize_forward_headers(raw_headers: dict[str, Any] | None) -> dict[str, Any]:
    """转发至重试队列或死信队列前剔除旧 CC / BCC 与冗余 x-death 路由头，防止二次路由放大或头膨胀。"""
    if not raw_headers:
        return {}
    return {
        key: value
        for key, value in raw_headers.items()
        if str(key).lower() not in _STRIPPED_FORWARD_HEADERS
    }


@dataclass(slots=True)
class EventMessage:
    """跨队列流转的标准事件信封。"""

    event_key: str
    routing_key: str
    payload: dict[str, Any]
    retry_count: int = 0
    headers: dict[str, Any] | None = None


EventHandler = Callable[[EventMessage], Awaitable[None]]


@runtime_checkable
class EventBroker(Protocol):
    """事件消息代理协议：生产环境使用 RabbitMqBroker，离线单测使用 InMemoryEventBroker。"""

    async def connect(self) -> None: ...

    async def close(self) -> None: ...

    async def publish(self, msg: EventMessage) -> None: ...

    async def consume(self, queue_name: str, handler: EventHandler) -> None: ...


class RabbitMqBroker:
    """基于 aio-pika 的生产级 RabbitMQ 客户端：

    - 发布连接与消费连接分离，避免消费背压阻塞 Publisher Confirms；
    - 每个业务队列使用独立消费信道并应用队列专属 prefetch_count；
    - 声明 Alternate Exchange（agent.ae -> agent.dlq）兜底无路由消息；
    - 转发/转 DLQ 自动剥离旧 CC/BCC/x-death，毒丸消息带异常保护与退避 NACK；
    - 优雅停机先取消 consumer tag，再等待在途任务排空与 ACK 后关闭信道与连接。
    """

    def __init__(
        self,
        url: str,
        *,
        prefetch_count: int = 4,
        max_retries: int = 3,
        heartbeat: int = 60,
        connect_timeout: float = 15.0,
        shutdown_drain_timeout: float = 30.0,
        connection_name_prefix: str = "agent-react",
        nack_backoff_seconds: float = 1.0,
    ) -> None:
        self._url = url
        self._prefetch_count = prefetch_count
        self._max_retries = max_retries
        self._heartbeat = heartbeat
        self._connect_timeout = connect_timeout
        self._shutdown_drain_timeout = shutdown_drain_timeout
        self._connection_name_prefix = connection_name_prefix
        self._nack_backoff_seconds = max(0.0, float(nack_backoff_seconds))

        self._connect_lock = asyncio.Lock()
        self._publish_connection: Any = None
        self._publish_channel: Any = None
        self._consume_connection: Any = None
        self._consume_channels: dict[str, Any] = {}

        self._events_exchange: Any = None
        self._retry_exchange: Any = None
        self._dlx_exchange: Any = None
        self._ae_exchange: Any = None
        self._queues: dict[str, Any] = {}
        self._consumer_tags: list[tuple[Any, str]] = []
        self._in_flight: set[asyncio.Task[Any]] = set()

    @staticmethod
    def _is_open(resource: Any) -> bool:
        return resource is not None and not getattr(resource, "is_closed", False)

    @staticmethod
    def _attach_connection_callbacks(connection: Any, role: str) -> None:
        reconnect_cbs = getattr(connection, "reconnect_callbacks", None)
        if reconnect_cbs is not None and hasattr(reconnect_cbs, "add"):
            reconnect_cbs.add(
                lambda *_args, _role=role: logger.info("RabbitMQ 连接已自动恢复", connection_role=_role)
            )
        close_cbs = getattr(connection, "close_callbacks", None)
        if close_cbs is not None and hasattr(close_cbs, "add"):
            close_cbs.add(
                lambda _sender=None, exc=None, _role=role: logger.warning(
                    "RabbitMQ 连接已关闭或断开",
                    connection_role=_role,
                    error=str(exc) if exc is not None else None,
                )
            )

    async def connect(self) -> None:
        """建立发布/消费双健壮连接、开启 Publisher Confirms 并幂等声明全部交换机与队列拓扑。"""
        async with self._connect_lock:
            if (
                self._is_open(self._publish_connection)
                and self._is_open(self._publish_channel)
                and self._is_open(self._consume_connection)
                and self._events_exchange is not None
            ):
                return

            import aio_pika  # 懒加载：保证未安装 aio-pika 的离线测试环境可正常导入本模块。

            if not self._is_open(self._publish_connection):
                self._publish_connection = await aio_pika.connect_robust(
                    self._url,
                    heartbeat=self._heartbeat,
                    timeout=self._connect_timeout,
                    client_properties={"connection_name": f"{self._connection_name_prefix}-publisher"},
                )
                self._attach_connection_callbacks(self._publish_connection, "publisher")

            if not self._is_open(self._consume_connection):
                self._consume_connection = await aio_pika.connect_robust(
                    self._url,
                    heartbeat=self._heartbeat,
                    timeout=self._connect_timeout,
                    client_properties={"connection_name": f"{self._connection_name_prefix}-consumer"},
                )
                self._attach_connection_callbacks(self._consume_connection, "consumer")

            if not self._is_open(self._publish_channel):
                self._publish_channel = await self._publish_connection.channel(publisher_confirms=True)

            # Alternate Exchange：兜底发往 agent.events 但无任何队列匹配的孤儿消息
            self._ae_exchange = await self._publish_channel.declare_exchange(
                AE_EXCHANGE,
                aio_pika.ExchangeType.FANOUT,
                durable=True,
            )
            self._dlx_exchange = await self._publish_channel.declare_exchange(
                DLX_EXCHANGE,
                aio_pika.ExchangeType.DIRECT,
                durable=True,
            )
            try:
                self._events_exchange = await self._publish_channel.declare_exchange(
                    EVENTS_EXCHANGE,
                    aio_pika.ExchangeType.TOPIC,
                    durable=True,
                    arguments={"alternate-exchange": AE_EXCHANGE},
                )
            except Exception as exc:
                err_text = str(exc)
                if "PRECONDITION_FAILED" not in err_text and "inequivalent" not in err_text.lower():
                    raise
                logger.warning(
                    "检测到既有交换机参数差异，重开信道并回退兼容声明（可通过 RabbitMQ Policy 动态补挂 alternate-exchange）",
                    exchange=EVENTS_EXCHANGE,
                    error=err_text,
                )
                # AMQP 0-9-1 在 406 PRECONDITION_FAILED 后会关闭当前 Channel，必须重开并重新绑定交换机句柄
                self._publish_channel = await self._publish_connection.channel(publisher_confirms=True)
                self._ae_exchange = await self._publish_channel.declare_exchange(
                    AE_EXCHANGE,
                    aio_pika.ExchangeType.FANOUT,
                    durable=True,
                )
                self._dlx_exchange = await self._publish_channel.declare_exchange(
                    DLX_EXCHANGE,
                    aio_pika.ExchangeType.DIRECT,
                    durable=True,
                )
                self._events_exchange = await self._publish_channel.declare_exchange(
                    EVENTS_EXCHANGE,
                    aio_pika.ExchangeType.TOPIC,
                    durable=True,
                )
            self._retry_exchange = await self._publish_channel.declare_exchange(
                RETRY_EXCHANGE,
                aio_pika.ExchangeType.DIRECT,
                durable=True,
            )

            # 死信队列同时绑定 DLX 与 Alternate Exchange
            dlq = await self._publish_channel.declare_queue(DLQ_QUEUE, durable=True)
            await dlq.bind(self._dlx_exchange, routing_key=DLQ_ROUTING_KEY)
            await dlq.bind(self._ae_exchange)
            self._queues[DLQ_QUEUE] = dlq

            # 三级阶梯 TTL+DLX 延迟重试队列（到期后通过 x-dead-letter-exchange 回流至 agent.events）
            for level in RETRY_LEVELS:
                retry_queue = await self._publish_channel.declare_queue(
                    level.queue_name,
                    durable=True,
                    arguments={
                        "x-message-ttl": level.ttl_ms,
                        "x-dead-letter-exchange": EVENTS_EXCHANGE,
                    },
                )
                await retry_queue.bind(self._retry_exchange, routing_key=level.routing_key)
                self._queues[level.queue_name] = retry_queue

            # 业务队列
            for binding in BUSINESS_QUEUES:
                queue = await self._publish_channel.declare_queue(binding.queue_name, durable=True)
                await queue.bind(self._events_exchange, routing_key=binding.routing_pattern)
                self._queues[binding.queue_name] = queue

            logger.info(
                "RabbitMQ 拓扑声明与双连接就绪",
                default_prefetch=self._prefetch_count,
                max_retries=self._max_retries,
                heartbeat=self._heartbeat,
            )

    async def close(self) -> None:
        """优雅停机：先取消全部消费者，再排空在途消息与 ACK，最后关闭全部信道与连接。"""
        for queue, tag in list(self._consumer_tags):
            try:
                await queue.cancel(tag)
            except Exception:
                logger.warning("取消 RabbitMQ 消费者失败", consumer_tag=tag, exc_info=True)
        self._consumer_tags.clear()

        pending = tuple(task for task in self._in_flight if not task.done())
        if pending:
            logger.info(
                "等待在途 RabbitMQ 消息处理完成并 ACK",
                in_flight=len(pending),
                timeout_seconds=self._shutdown_drain_timeout,
            )
            try:
                await asyncio.wait_for(
                    asyncio.gather(*pending, return_exceptions=True),
                    timeout=self._shutdown_drain_timeout,
                )
            except asyncio.TimeoutError:
                remaining = sum(1 for task in pending if not task.done())
                logger.warning(
                    "等待在途 RabbitMQ 消息排空超时，继续关闭连接",
                    remaining=remaining,
                    timeout_seconds=self._shutdown_drain_timeout,
                )

        for queue_name, ch in list(self._consume_channels.items()):
            if self._is_open(ch):
                try:
                    await ch.close()
                except Exception:
                    logger.warning("关闭消费信道失败", queue=queue_name, exc_info=True)
        self._consume_channels.clear()

        if self._is_open(self._publish_channel):
            try:
                await self._publish_channel.close()
            except Exception:
                logger.warning("关闭发布信道失败", exc_info=True)
        self._publish_channel = None

        if self._is_open(self._consume_connection):
            try:
                await self._consume_connection.close()
            except Exception:
                logger.warning("关闭消费连接失败", exc_info=True)
        self._consume_connection = None

        if self._is_open(self._publish_connection):
            try:
                await self._publish_connection.close()
            except Exception:
                logger.warning("关闭发布连接失败", exc_info=True)
        self._publish_connection = None

        self._events_exchange = None
        self._retry_exchange = None
        self._dlx_exchange = None
        self._ae_exchange = None
        self._queues.clear()
        logger.info("RabbitMQ 连接已优雅关闭")

    def _build_pika_message(
        self,
        aio_pika: Any,
        msg: EventMessage,
        *,
        extra_headers: dict[str, Any] | None = None,
    ) -> Any:
        headers = sanitize_forward_headers(msg.headers)
        headers["x-retry-count"] = msg.retry_count
        headers["x-original-routing-key"] = msg.routing_key
        if extra_headers:
            headers.update(extra_headers)

        body = json.dumps(msg.payload, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
        return aio_pika.Message(
            body=body,
            content_type="application/json",
            delivery_mode=aio_pika.DeliveryMode.PERSISTENT,
            message_id=msg.event_key,
            headers=headers,
        )

    async def publish(self, msg: EventMessage) -> None:
        """持久化发布事件到主 Topic 交换机 agent.events（通过独立发布连接 + Publisher Confirms）。"""
        if self._events_exchange is None or not self._is_open(self._publish_channel):
            await self.connect()

        import aio_pika

        pika_msg = self._build_pika_message(aio_pika, msg)
        await self._events_exchange.publish(pika_msg, routing_key=msg.routing_key)

    async def consume(self, queue_name: str, handler: EventHandler) -> None:
        """在指定业务队列的独立消费信道上注册手动 ACK 消费者，失败按阶梯重试或路由至死信队列。"""
        if not self._is_open(self._consume_connection):
            await self.connect()

        import aio_pika

        consume_channel = self._consume_channels.get(queue_name)
        if not self._is_open(consume_channel):
            consume_channel = await self._consume_connection.channel()
            queue_prefetch = get_queue_prefetch_count(queue_name, default=self._prefetch_count)
            await consume_channel.set_qos(prefetch_count=queue_prefetch)
            self._consume_channels[queue_name] = consume_channel
        else:
            queue_prefetch = get_queue_prefetch_count(queue_name, default=self._prefetch_count)

        queue = await consume_channel.declare_queue(queue_name, durable=True)
        self._queues[queue_name] = queue

        async def _nack_with_backoff(incoming: Any) -> None:
            if self._nack_backoff_seconds > 0:
                await asyncio.sleep(self._nack_backoff_seconds)
            await incoming.nack(requeue=True)

        async def _on_message(incoming: Any) -> None:
            current_task = asyncio.current_task()
            if current_task is not None:
                self._in_flight.add(current_task)
            try:
                raw_headers = dict(getattr(incoming, "headers", None) or {})
                clean_headers = sanitize_forward_headers(raw_headers)
                try:
                    payload = json.loads(incoming.body.decode("utf-8"))
                    if not isinstance(payload, dict):
                        raise ValueError("事件载荷必须为 JSON 对象")
                except Exception as exc:
                    logger.error(
                        "RabbitMQ 消息反序列化失败，直接转入死信队列",
                        queue=queue_name,
                        message_id=getattr(incoming, "message_id", None),
                        error=str(exc),
                    )
                    dlq_msg = aio_pika.Message(
                        body=incoming.body,
                        content_type="application/json",
                        delivery_mode=aio_pika.DeliveryMode.PERSISTENT,
                        message_id=getattr(incoming, "message_id", None),
                        headers={
                            **clean_headers,
                            "x-last-error": str(exc)[:500],
                            "x-source-queue": queue_name,
                        },
                    )
                    try:
                        await self._dlx_exchange.publish(dlq_msg, routing_key=DLQ_ROUTING_KEY)
                        await incoming.ack()
                    except Exception:
                        logger.exception(
                            "毒丸消息转入死信队列失败，退避后 NACK 重入队",
                            queue=queue_name,
                            message_id=getattr(incoming, "message_id", None),
                        )
                        await _nack_with_backoff(incoming)
                    return

                event_key = str(getattr(incoming, "message_id", "") or payload.get("event_key") or "")
                original_rk = str(
                    clean_headers.get("x-original-routing-key")
                    or getattr(incoming, "routing_key", "")
                    or ""
                )
                try:
                    retry_count = int(clean_headers.get("x-retry-count", 0))
                except (TypeError, ValueError):
                    retry_count = 0

                event = EventMessage(
                    event_key=event_key,
                    routing_key=original_rk,
                    payload=payload,
                    retry_count=retry_count,
                    headers=clean_headers,
                )

                try:
                    await handler(event)
                except Exception as exc:
                    target_exchange_name, target_rk = select_retry_routing_key(retry_count, self._max_retries)
                    next_event = EventMessage(
                        event_key=event.event_key,
                        routing_key=original_rk,
                        payload=event.payload,
                        retry_count=retry_count + 1 if target_exchange_name == RETRY_EXCHANGE else retry_count,
                        headers=clean_headers,
                    )
                    extra: dict[str, Any] = {
                        "x-last-error": str(exc)[:500],
                        "x-source-queue": queue_name,
                    }
                    if target_exchange_name == RETRY_EXCHANGE:
                        # AMQP CC 路由头：TTL 到期死信回 agent.events 时按原业务 routing_key 重新投递回原业务队列。
                        extra["CC"] = [original_rk]
                        target_exchange = self._retry_exchange
                        logger.warning(
                            "事件消费失败，转入阶梯重试队列",
                            queue=queue_name,
                            event_key=event.event_key,
                            retry_count=next_event.retry_count,
                            retry_routing_key=target_rk,
                            error=str(exc),
                        )
                    else:
                        target_exchange = self._dlx_exchange
                        logger.error(
                            "事件重试次数耗尽，转入死信队列 agent.dlq",
                            queue=queue_name,
                            event_key=event.event_key,
                            retry_count=retry_count,
                            error=str(exc),
                        )
                    try:
                        republish_msg = self._build_pika_message(aio_pika, next_event, extra_headers=extra)
                        await target_exchange.publish(republish_msg, routing_key=target_rk)
                        await incoming.ack()
                    except Exception:
                        logger.exception(
                            "重投重试队列或死信队列失败，退避后 NACK 重入队",
                            queue=queue_name,
                            event_key=event.event_key,
                        )
                        await _nack_with_backoff(incoming)
                else:
                    await incoming.ack()
            finally:
                if current_task is not None:
                    self._in_flight.discard(current_task)

        tag = await queue.consume(_on_message, no_ack=False)
        self._consumer_tags.append((queue, tag))
        logger.info("已启动 RabbitMQ 消费者", queue=queue_name, consumer_tag=tag, prefetch_count=queue_prefetch)


@dataclass
class InMemoryEventBroker:
    """轻量级内存事件代理：完整实现 EventBroker 协议，供离线单测确定性验证发布、阶梯重试与 DLQ。"""

    max_retries: int = 3
    connected: bool = False
    published: list[EventMessage] = field(default_factory=list)
    retried: list[tuple[str, EventMessage]] = field(default_factory=list)
    dlq: list[EventMessage] = field(default_factory=list)
    queues: dict[str, list[EventMessage]] = field(default_factory=dict)
    consumers: dict[str, EventHandler] = field(default_factory=dict)
    publish_failures_remaining: int = 0
    publish_error: Exception | None = None

    async def connect(self) -> None:
        self.connected = True
        for binding in BUSINESS_QUEUES:
            self.queues.setdefault(binding.queue_name, [])

    async def close(self) -> None:
        self.connected = False

    async def publish(self, msg: EventMessage) -> None:
        if self.publish_failures_remaining > 0:
            self.publish_failures_remaining -= 1
            raise self.publish_error or RuntimeError("simulated broker publish failure")

        self.published.append(msg)
        matched = False
        for binding in BUSINESS_QUEUES:
            if topic_matches(msg.routing_key, binding.routing_pattern):
                self.queues.setdefault(binding.queue_name, []).append(msg)
                matched = True
        if not matched:
            self.dlq.append(msg)

    async def consume(self, queue_name: str, handler: EventHandler) -> None:
        self.queues.setdefault(queue_name, [])
        self.consumers[queue_name] = handler

    async def deliver_one(self, queue_name: str, handler: EventHandler | None = None) -> bool:
        """从指定队列取出 1 条消息并执行回调，失败按阶梯重试或写入 DLQ；返回是否处理了消息。"""
        active_handler = handler or self.consumers.get(queue_name)
        if active_handler is None:
            raise RuntimeError(f"队列 {queue_name!r} 未注册消费者")
        queue = self.queues.setdefault(queue_name, [])
        if not queue:
            return False

        msg = queue.pop(0)
        try:
            await active_handler(msg)
        except Exception as exc:
            target_exchange, target_rk = select_retry_routing_key(msg.retry_count, self.max_retries)
            headers = {
                **sanitize_forward_headers(msg.headers),
                "x-last-error": str(exc)[:500],
                "x-source-queue": queue_name,
            }
            if target_exchange == RETRY_EXCHANGE:
                retried_msg = EventMessage(
                    event_key=msg.event_key,
                    routing_key=msg.routing_key,
                    payload=msg.payload,
                    retry_count=msg.retry_count + 1,
                    headers=headers,
                )
                self.retried.append((target_rk, retried_msg))
                # 模拟 TTL 到期后回流至原业务队列，便于单测连续驱动多轮重试
                queue.append(retried_msg)
            else:
                dlq_msg = EventMessage(
                    event_key=msg.event_key,
                    routing_key=msg.routing_key,
                    payload=msg.payload,
                    retry_count=msg.retry_count,
                    headers=headers,
                )
                self.dlq.append(dlq_msg)
        return True

    async def drain_queue(self, queue_name: str, handler: EventHandler | None = None, *, max_steps: int = 100) -> int:
        """持续投递直到队列清空或达到上限步数（防止测试死循环）。"""
        processed = 0
        while processed < max_steps and await self.deliver_one(queue_name, handler):
            processed += 1
        return processed
