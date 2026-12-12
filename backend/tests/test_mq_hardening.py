# 阶段 1 RabbitMQ + Transactional Outbox 生产级加固与合规/清理链路闭环单测。

from __future__ import annotations

import asyncio
from contextlib import asynccontextmanager
from datetime import datetime, timedelta, timezone
from pathlib import Path
import sys
from threading import Event as ThreadEvent
from types import ModuleType, SimpleNamespace
from unittest.mock import AsyncMock
from uuid import uuid4

import pytest
from langchain_core.messages import AIMessage, HumanMessage

from app.core.config import RabbitMQSettings, settings
from app.infra import database as db_module
from app.infra import garbage_collector as gc_module
from app.infra.mq import (
    AE_EXCHANGE,
    DLQ_QUEUE,
    DLQ_ROUTING_KEY,
    DLX_EXCHANGE,
    EVENTS_EXCHANGE,
    OUTBOX_NOTIFY_CHANNEL,
    QUEUE_CHAT_COMPLIANCE,
    QUEUE_KNOWLEDGE_INGEST,
    QUEUE_RESOURCE_CLEANUP,
    RETRY_EXCHANGE,
    ROUTING_CHAT_COMPLIANCE_CHECK,
    ROUTING_RESOURCE_CLEANUP_REQUESTED,
    EventMessage,
    IdempotentEventDispatcher,
    InMemoryEventBroker,
    OutboxEvent,
    OutboxRelay,
    RabbitMqBroker,
    enqueue_outbox_event,
    get_queue_prefetch_count,
    handle_resource_cleanup,
    sanitize_forward_headers,
)
from app.infra.object_storage import ObjectStorage
from app.modules.runs.compliance_coordinator import PostReplyComplianceCoordinator
from app.modules.runs.concurrency import InMemoryRunGateBackend, RunGate
from app.modules.runs.engine.schemas import ReviewDecision
from app.modules.runs.engine.stream import RunExecutionSummary
from app.modules.runs.mq_handlers import (
    enqueue_compliance_check_event,
    handle_chat_compliance_check,
    make_chat_compliance_handler,
)
from scripts import mq_dlq_replay


# ---------------------------------------------------------------------------
# Helpers: Fake aio_pika for offline RabbitMqBroker / DLQ replay tests
# ---------------------------------------------------------------------------


def _build_fake_aio_pika():
    created_connections: list[FakeConnection] = []

    class FakeExchangeType:
        TOPIC = "topic"
        DIRECT = "direct"
        FANOUT = "fanout"

    class FakeDeliveryMode:
        PERSISTENT = 2

    class FakeMessage:
        def __init__(self, body: bytes, *, content_type=None, delivery_mode=None, message_id=None, headers=None):
            self.body = body
            self.content_type = content_type
            self.delivery_mode = delivery_mode
            self.message_id = message_id
            self.headers = dict(headers or {})

    class FakeExchange:
        def __init__(self, name: str, ex_type: str, durable: bool, arguments=None):
            self.name = name
            self.type = ex_type
            self.durable = durable
            self.arguments = dict(arguments or {})
            self.published: list[tuple[FakeMessage, str]] = []
            self.fail_publish: Exception | None = None

        async def publish(self, message: FakeMessage, *, routing_key: str):
            if self.fail_publish is not None:
                raise self.fail_publish
            self.published.append((message, routing_key))

    class FakeQueue:
        def __init__(self, name: str, durable: bool, arguments=None):
            self.name = name
            self.durable = durable
            self.arguments = dict(arguments or {})
            self.bindings: list[tuple[str, str | None]] = []
            self.callback = None
            self.cancelled_tags: list[str] = []
            self.messages: list[Any] = []

        async def bind(self, exchange: FakeExchange, routing_key: str | None = None):
            self.bindings.append((exchange.name, routing_key))

        async def consume(self, callback, *, no_ack: bool = False):
            self.callback = callback
            return f"tag-{self.name}"

        async def cancel(self, tag: str):
            self.cancelled_tags.append(tag)

        async def get(self, *, no_ack: bool = False, fail: bool = False):
            if not self.messages:
                return None
            return self.messages.pop(0)

    class FakeChannel:
        def __init__(self, *, publisher_confirms: bool = False):
            self.publisher_confirms = publisher_confirms
            self.prefetch_count: int | None = None
            self.is_closed = False
            self.exchanges: dict[str, FakeExchange] = {}
            self.queues: dict[str, FakeQueue] = {}

        async def set_qos(self, *, prefetch_count: int):
            self.prefetch_count = prefetch_count

        async def declare_exchange(self, name: str, ex_type: str, *, durable: bool = True, arguments=None):
            ex = FakeExchange(name, ex_type, durable, arguments)
            self.exchanges[name] = ex
            return ex

        async def get_exchange(self, name: str, *, ensure: bool = False):
            if name not in self.exchanges:
                self.exchanges[name] = FakeExchange(name, "topic", True)
            return self.exchanges[name]

        async def declare_queue(self, name: str, *, durable: bool = True, arguments=None):
            if name not in self.queues:
                self.queues[name] = FakeQueue(name, durable, arguments)
            return self.queues[name]

        async def close(self):
            self.is_closed = True

    class FakeConnection:
        def __init__(self, url: str, kwargs: dict):
            self.url = url
            self.kwargs = kwargs
            self.is_closed = False
            self.channels: list[FakeChannel] = []
            self.reconnect_callbacks: set = set()
            self.close_callbacks: set = set()

        async def channel(self, *, publisher_confirms: bool = False):
            ch = FakeChannel(publisher_confirms=publisher_confirms)
            self.channels.append(ch)
            return ch

        async def close(self):
            self.is_closed = True

    async def connect_robust(url: str, **kwargs):
        conn = FakeConnection(url, kwargs)
        created_connections.append(conn)
        return conn

    mod = ModuleType("aio_pika")
    mod.ExchangeType = FakeExchangeType
    mod.DeliveryMode = FakeDeliveryMode
    mod.Message = FakeMessage
    mod.connect_robust = connect_robust
    return mod, created_connections


# ---------------------------------------------------------------------------
# P0-4 / P1-1 / P1-4 / P2-3: Config, separate connections/channels, QoS, AE, graceful drain
# ---------------------------------------------------------------------------


def test_rabbitmq_settings_tls_and_hardening_fields(monkeypatch):
    monkeypatch.delenv("RABBITMQ_USE_TLS", raising=False)
    cfg = RabbitMQSettings()
    assert cfg.use_tls is False
    assert cfg.heartbeat == 60
    assert cfg.connect_timeout == 15.0
    assert cfg.shutdown_drain_timeout == 30.0
    assert cfg.max_publish_attempts == 10
    assert cfg.url.startswith("amqp://")

    tls_cfg = RabbitMQSettings(RABBITMQ_USE_TLS=True, RABBITMQ_PORT=5671)
    assert tls_cfg.url.startswith("amqps://")
    assert "@127.0.0.1:5671/" in tls_cfg.url


def test_per_queue_prefetch_count_topology():
    assert get_queue_prefetch_count(QUEUE_KNOWLEDGE_INGEST) == 1
    assert get_queue_prefetch_count(QUEUE_RESOURCE_CLEANUP) == 4
    assert get_queue_prefetch_count(QUEUE_CHAT_COMPLIANCE) == 4
    assert get_queue_prefetch_count("q.unknown", default=7) == 7


@pytest.mark.asyncio
async def test_broker_separate_connections_per_queue_qos_ae_and_graceful_drain(monkeypatch):
    fake_pika, connections = _build_fake_aio_pika()
    monkeypatch.setitem(sys.modules, "aio_pika", fake_pika)

    broker = RabbitMqBroker(
        "amqp://agent:pass@127.0.0.1:5672/",
        prefetch_count=4,
        max_retries=3,
        heartbeat=45,
        connect_timeout=12.0,
        shutdown_drain_timeout=5.0,
        nack_backoff_seconds=0.0,
    )
    await broker.connect()

    # 发布连接与消费连接分离
    assert len(connections) == 2
    pub_conn, con_conn = connections
    assert pub_conn.kwargs["heartbeat"] == 45
    assert pub_conn.kwargs["timeout"] == 12.0
    assert pub_conn.kwargs["client_properties"]["connection_name"].endswith("-publisher")
    assert con_conn.kwargs["client_properties"]["connection_name"].endswith("-consumer")
    assert len(pub_conn.reconnect_callbacks) == 1
    assert len(pub_conn.close_callbacks) == 1

    # Publisher Confirms 仅在发布信道启用；agent.events 绑定 Alternate Exchange -> agent.dlq
    pub_ch = pub_conn.channels[0]
    assert pub_ch.publisher_confirms is True
    assert pub_ch.exchanges[AE_EXCHANGE].type == "fanout"
    assert pub_ch.exchanges[EVENTS_EXCHANGE].arguments == {"alternate-exchange": AE_EXCHANGE}
    assert (DLX_EXCHANGE, DLQ_ROUTING_KEY) in pub_ch.queues[DLQ_QUEUE].bindings
    assert (AE_EXCHANGE, None) in pub_ch.queues[DLQ_QUEUE].bindings

    # 每个业务队列使用独立消费信道并应用独立 prefetch_count
    started = asyncio.Event()
    release = asyncio.Event()
    acked = asyncio.Event()

    async def slow_handler(msg: EventMessage) -> None:
        started.set()
        await release.wait()

    await broker.consume(QUEUE_KNOWLEDGE_INGEST, slow_handler)
    await broker.consume(QUEUE_RESOURCE_CLEANUP, slow_handler)
    await broker.consume(QUEUE_CHAT_COMPLIANCE, slow_handler)

    assert len(con_conn.channels) == 3
    assert [ch.prefetch_count for ch in con_conn.channels] == [1, 4, 4]

    # 模拟在途消息：close() 必须先 cancel consumer tag，再等待在途消息完成并 ACK 后再关闭连接
    ingest_queue = con_conn.channels[0].queues[QUEUE_KNOWLEDGE_INGEST]

    class FakeIncoming:
        body = b'{"doc_id":"d1"}'
        message_id = "evt-drain-1"
        routing_key = "knowledge.ingest.requested"
        headers = {"x-retry-count": 0}

        async def ack(self):
            acked.set()

        async def nack(self, *, requeue: bool = True):
            pass

    in_flight_task = asyncio.create_task(ingest_queue.callback(FakeIncoming()))
    await started.wait()

    close_task = asyncio.create_task(broker.close())
    await asyncio.sleep(0.05)
    # consumer tag 已取消，但因为消息仍在处理中，连接尚未关闭
    assert ingest_queue.cancelled_tags == [f"tag-{QUEUE_KNOWLEDGE_INGEST}"]
    assert con_conn.is_closed is False
    assert pub_conn.is_closed is False

    release.set()
    await close_task
    await in_flight_task

    assert acked.is_set() is True
    assert con_conn.is_closed is True
    assert pub_conn.is_closed is True


# ---------------------------------------------------------------------------
# P0-5: Poison pill protection, CC/BCC/x-death header sanitization, backoff NACK
# ---------------------------------------------------------------------------


@pytest.mark.asyncio
async def test_broker_poison_pill_and_header_sanitization_and_backoff_nack(monkeypatch):
    fake_pika, connections = _build_fake_aio_pika()
    monkeypatch.setitem(sys.modules, "aio_pika", fake_pika)

    sleep_calls: list[float] = []

    async def fake_sleep(delay: float):
        sleep_calls.append(delay)

    monkeypatch.setattr("app.infra.mq.broker.asyncio.sleep", fake_sleep)

    broker = RabbitMqBroker("amqp://agent:pass@127.0.0.1:5672/", max_retries=1, nack_backoff_seconds=0.5)
    await broker.connect()

    pub_ch = connections[0].channels[0]
    dlx = pub_ch.exchanges[DLX_EXCHANGE]
    retry_ex = pub_ch.exchanges[RETRY_EXCHANGE]

    async def failing_handler(msg: EventMessage) -> None:
        raise RuntimeError("downstream failed")

    await broker.consume(QUEUE_RESOURCE_CLEANUP, failing_handler)
    cleanup_queue = connections[1].channels[0].queues[QUEUE_RESOURCE_CLEANUP]

    # 1. 毒丸消息：反序列化失败转入 DLQ，同时剥离旧 CC/BCC/x-death
    poison_acked = False
    poison_nacked = False

    class PoisonIncoming:
        body = b"{invalid-json"
        message_id = "poison-1"
        routing_key = ROUTING_RESOURCE_CLEANUP_REQUESTED
        headers = {"CC": ["old.rk"], "BCC": ["secret"], "x-death": [{"count": 2}], "x-trace": "t1"}

        async def ack(self):
            nonlocal poison_acked
            poison_acked = True

        async def nack(self, *, requeue: bool = True):
            nonlocal poison_nacked
            poison_nacked = requeue

    await cleanup_queue.callback(PoisonIncoming())
    assert poison_acked is True
    assert poison_nacked is False
    assert len(dlx.published) == 1
    dlq_msg, dlq_rk = dlx.published[0]
    assert dlq_rk == DLQ_ROUTING_KEY
    assert "CC" not in dlq_msg.headers
    assert "BCC" not in dlq_msg.headers
    assert "x-death" not in dlq_msg.headers
    assert dlq_msg.headers["x-trace"] == "t1"
    assert dlq_msg.headers["x-source-queue"] == QUEUE_RESOURCE_CLEANUP

    # 2. 毒丸转 DLQ 失败时：退避后 NACK(requeue=True)，不抛未捕获异常
    dlx.fail_publish = RuntimeError("broker down")
    poison_acked = False
    poison_nacked = False
    await cleanup_queue.callback(PoisonIncoming())
    assert poison_acked is False
    assert poison_nacked is True
    assert sleep_calls == [0.5]
    dlx.fail_publish = None

    # 3. 业务异常转重试：剥离旧 CC/BCC/x-death，写入干净的单一新 CC=[original_rk]
    retry_acked = False

    class RetryIncoming:
        body = b'{"doc_ids":["d1"]}'
        message_id = "retry-1"
        routing_key = ROUTING_RESOURCE_CLEANUP_REQUESTED
        headers = {
            "x-retry-count": 0,
            "CC": ["stale.a", "stale.b"],
            "BCC": ["stale.c"],
            "x-death": [{"count": 5}],
        }

        async def ack(self):
            nonlocal retry_acked
            retry_acked = True

        async def nack(self, *, requeue: bool = True):
            pass

    await cleanup_queue.callback(RetryIncoming())
    assert retry_acked is True
    assert len(retry_ex.published) == 1
    retry_msg, retry_rk = retry_ex.published[0]
    assert retry_rk == "retry.10s"
    assert retry_msg.headers["CC"] == [ROUTING_RESOURCE_CLEANUP_REQUESTED]
    assert "BCC" not in retry_msg.headers
    assert "x-death" not in retry_msg.headers
    assert retry_msg.headers["x-retry-count"] == 1

    # 4. 重试耗尽转 DLQ：不得携带 CC/BCC/x-death
    dlx.published.clear()

    class ExhaustedIncoming:
        body = b'{"doc_ids":["d1"]}'
        message_id = "exhausted-1"
        routing_key = ROUTING_RESOURCE_CLEANUP_REQUESTED
        headers = {"x-retry-count": 1, "CC": ["stale.rk"], "x-death": [{"count": 1}]}

        async def ack(self):
            pass

        async def nack(self, *, requeue: bool = True):
            pass

    await cleanup_queue.callback(ExhaustedIncoming())
    assert len(dlx.published) == 1
    exhausted_msg, _ = dlx.published[0]
    assert "CC" not in exhausted_msg.headers
    assert "x-death" not in exhausted_msg.headers


# ---------------------------------------------------------------------------
# P0-2 + P1-3 + P2-2: Outbox two-phase lease, PG NOTIFY, connection-error short-circuit
# ---------------------------------------------------------------------------


@pytest.mark.asyncio
async def test_enqueue_outbox_event_sends_pg_notify():
    executed: list[tuple[str, dict | None]] = []

    class FakeSession:
        async def execute(self, stmt, params=None):
            executed.append((str(stmt), params))

    await enqueue_outbox_event(
        FakeSession(),  # type: ignore[arg-type]
        event_key="evt-notify-1",
        routing_key=ROUTING_RESOURCE_CLEANUP_REQUESTED,
        payload={"kb_id": "kb-1"},
    )
    assert len(executed) == 2
    assert "pg_notify" in executed[1][0]
    assert executed[1][1] == {"channel": OUTBOX_NOTIFY_CHANNEL}


@pytest.mark.asyncio
async def test_outbox_relay_two_phase_lease_short_circuit_and_reclaim():
    base_time = datetime(2026, 12, 12, 12, 0, 0, tzinfo=timezone.utc)
    rows = [
        OutboxEvent(
            id=uuid4(),
            event_key=f"evt-{i}",
            routing_key=ROUTING_RESOURCE_CLEANUP_REQUESTED,
            payload={"i": i},
            status="pending",
            attempts=0,
            last_error=None,
            available_at=base_time,
            locked_until=None,
            published_at=None,
            created_at=base_time,
        )
        for i in range(3)
    ]

    active_tx = False
    tx_active_during_publish: list[bool] = []

    class FakeScalars:
        def __init__(self, items):
            self._items = items

        def all(self):
            return list(self._items)

    class FakeSession:
        def __init__(self, now_ref: list[datetime]):
            self._now_ref = now_ref

        async def scalars(self, stmt):
            due = [
                r for r in rows
                if (r.status == "pending" and r.available_at <= self._now_ref[0])
                or (r.status == "processing" and r.locked_until is not None and r.locked_until <= self._now_ref[0])
            ]
            return FakeScalars(due)

        async def execute(self, stmt):
            params = stmt.compile().params
            target_ids = None
            for k, v in params.items():
                if "id" in k:
                    target_ids = set(v) if isinstance(v, (list, tuple, set)) else {v}
                    break
            for r in rows:
                if target_ids is None or r.id in target_ids:
                    for field_name in ("status", "attempts", "last_error", "available_at", "published_at", "locked_until"):
                        if field_name in params:
                            setattr(r, field_name, params[field_name])

        async def commit(self):
            pass

    now_ref = [base_time]

    @asynccontextmanager
    async def fake_session_factory():
        nonlocal active_tx
        active_tx = True
        try:
            yield FakeSession(now_ref)
        finally:
            active_tx = False

    class AMQPConnectionError(Exception):
        pass

    fail_evt1 = True

    class TrackingBroker(InMemoryEventBroker):
        async def publish(self, msg: EventMessage) -> None:
            tx_active_during_publish.append(active_tx)
            if fail_evt1 and msg.event_key == "evt-1":
                raise AMQPConnectionError("connection dropped")
            await super().publish(msg)

    broker = TrackingBroker()
    await broker.connect()

    relay = OutboxRelay(
        broker,
        session_factory=fake_session_factory,
        base_backoff_seconds=5.0,
        max_publish_attempts=3,
        lease_seconds=30.0,
        enable_pg_listen=False,
    )

    published = await relay.publish_once(now=base_time)
    # 阶段 2 发布期间绝对不持有数据库事务
    assert tx_active_during_publish == [False, False]
    assert published == 1
    # evt-0 成功发布
    assert rows[0].status == "published"
    assert rows[0].locked_until is None
    # evt-1 触发连接异常：attempts=1，退避并释放租约
    assert rows[1].status == "pending"
    assert rows[1].attempts == 1
    assert rows[1].locked_until is None
    # evt-2 被连接异常短路：未尝试发送，仅释放租约回到 pending，attempts 保持为 0！
    assert rows[2].status == "pending"
    assert rows[2].attempts == 0
    assert rows[2].locked_until is None

    # 模拟 Broker 恢复且遗留过期租约（processing 且 locked_until <= now）可被重新认领
    fail_evt1 = False
    rows[2].status = "processing"
    rows[2].locked_until = base_time + timedelta(seconds=10)
    now_ref[0] = base_time + timedelta(seconds=15)
    reclaimed = await relay.publish_once(now=now_ref[0])
    assert reclaimed == 2  # evt-1 (backoff 5s 已过) + evt-2 (租约已过期)
    assert all(r.status == "published" for r in rows)


@pytest.mark.asyncio
async def test_outbox_relay_wakes_immediately_on_pg_notify():
    notify_queue: asyncio.Queue[SimpleNamespace] = asyncio.Queue()

    class FakeListenConn:
        async def __aenter__(self):
            return self

        async def __aexit__(self, *args):
            return False

        async def execute(self, sql: str):
            assert OUTBOX_NOTIFY_CHANNEL in sql

        async def notifies(self):
            while True:
                item = await notify_queue.get()
                yield item

    async def fake_connect(*_args, **_kwargs):
        return FakeListenConn()

    broker = InMemoryEventBroker()
    await broker.connect()
    relay = OutboxRelay(
        broker,
        poll_interval=60.0,  # 极长兜底轮询，验证完全依赖 NOTIFY 唤醒
        enable_pg_listen=True,
        pg_listen_connect_fn=fake_connect,
    )

    publish_calls = 0
    second_call = asyncio.Event()

    async def fake_publish_once(*, now=None):
        nonlocal publish_calls
        publish_calls += 1
        if publish_calls >= 2:
            second_call.set()
        return 0

    relay.publish_once = fake_publish_once  # type: ignore[method-assign]

    stop = ThreadEvent()
    task = asyncio.create_task(relay.run_forever(stop))
    await asyncio.sleep(0.05)
    await notify_queue.put(SimpleNamespace(channel=OUTBOX_NOTIFY_CHANNEL, payload=""))
    await asyncio.wait_for(second_call.wait(), timeout=2.0)
    stop.set()
    task.cancel()
    try:
        await task
    except asyncio.CancelledError:
        pass
    assert publish_calls >= 2


# ---------------------------------------------------------------------------
# P0-3: Composite key (consumer, event_key) + lease takeover after crash
# ---------------------------------------------------------------------------


@pytest.mark.asyncio
async def test_idempotent_dispatcher_composite_key_and_expired_lease_takeover():
    records: dict[tuple[str, str], dict] = {}
    now_ref = [datetime(2026, 12, 12, 12, 0, 0, tzinfo=timezone.utc)]

    class FakeSession:
        async def scalar(self, stmt):
            params = stmt.compile().params
            pair = (params["consumer"], params["event_key"])
            current = now_ref[0]
            existing = records.get(pair)
            if existing is None:
                records[pair] = {
                    "status": params["status"],
                    "lease_until": params["lease_until"],
                    "processed_at": params["processed_at"],
                }
                return params["event_key"]
            if (
                existing["status"] == "processing"
                and existing["lease_until"] is not None
                and existing["lease_until"] <= current
            ):
                existing["status"] = "processing"
                existing["lease_until"] = params["lease_until"]
                existing["processed_at"] = params["processed_at"]
                return params["event_key"]
            return None

        async def execute(self, stmt):
            sql = str(stmt).upper()
            params = stmt.compile().params
            consumer = next((v for k, v in params.items() if "consumer" in k), None)
            event_key = next((v for k, v in params.items() if "event_key" in k), None)
            if consumer is None or event_key is None:
                return
            pair = (consumer, event_key)
            if sql.startswith("DELETE"):
                if pair in records and records[pair]["status"] == "processing":
                    del records[pair]
            elif sql.startswith("UPDATE") and pair in records:
                records[pair]["status"] = params.get("status", "completed")
                records[pair]["lease_until"] = params.get("lease_until")

        async def commit(self):
            pass

    @asynccontextmanager
    async def fake_session_factory():
        yield FakeSession()

    calls: list[str] = []

    async def handler_a(msg: EventMessage) -> None:
        calls.append(f"A:{msg.event_key}")

    async def handler_b(msg: EventMessage) -> None:
        calls.append(f"B:{msg.event_key}")

    disp_a = IdempotentEventDispatcher("consumer_a", handler_a, session_factory=fake_session_factory, lease_seconds=60.0)
    disp_b = IdempotentEventDispatcher("consumer_b", handler_b, session_factory=fake_session_factory, lease_seconds=60.0)
    msg = EventMessage(event_key="shared-evt-1", routing_key=ROUTING_RESOURCE_CLEANUP_REQUESTED, payload={})

    # 1. 不同 consumer 消费同一 event_key 互不阻塞（复合主键）
    await disp_a(msg, now=now_ref[0])
    await disp_b(msg, now=now_ref[0])
    assert calls == ["A:shared-evt-1", "B:shared-evt-1"]
    assert records[("consumer_a", "shared-evt-1")]["status"] == "completed"
    assert records[("consumer_b", "shared-evt-1")]["status"] == "completed"

    # 2. 模拟 OOM/SIGKILL 崩溃：留下 status='processing' 且 lease_until 尚未过期 -> 暂不重复执行
    crash_msg = EventMessage(event_key="crash-evt-1", routing_key=ROUTING_RESOURCE_CLEANUP_REQUESTED, payload={})
    records[("consumer_a", "crash-evt-1")] = {
        "status": "processing",
        "lease_until": now_ref[0] + timedelta(seconds=30),
        "processed_at": now_ref[0],
    }
    await disp_a(crash_msg, now=now_ref[0])
    assert "A:crash-evt-1" not in calls

    # 3. 租约过期后重新投递 -> 原子接管并完成，随后标记 completed
    now_ref[0] = now_ref[0] + timedelta(seconds=31)
    await disp_a(crash_msg, now=now_ref[0])
    assert "A:crash-evt-1" in calls
    assert records[("consumer_a", "crash-evt-1")]["status"] == "completed"
    assert records[("consumer_a", "crash-evt-1")]["lease_until"] is None

    # 4. 完成后再次重复投递 -> 永久跳过
    await disp_a(crash_msg, now=now_ref[0] + timedelta(hours=1))
    assert calls.count("A:crash-evt-1") == 1


# ---------------------------------------------------------------------------
# P0-1: Compliance MQ activation + full worker closure (context -> review -> RunGate -> Checkpointer -> ThreadEventBus)
# ---------------------------------------------------------------------------


@pytest.mark.asyncio
async def test_compliance_coordinator_enqueues_to_outbox_even_with_callback(monkeypatch):
    enqueued: list[dict] = []

    async def fake_enqueue(**kwargs):
        enqueued.append(kwargs)

    monkeypatch.setattr("app.modules.runs.compliance_coordinator.enqueue_compliance_check_event", fake_enqueue)
    monkeypatch.setattr(settings.rabbitmq, "enabled", True)

    coordinator = PostReplyComplianceCoordinator()
    thread_id = uuid4()
    summary = RunExecutionSummary(
        run_id="run-comp-1",
        thread_id=thread_id,
        status="completed",
        response_branch="normal",
        final_message_id="ai-msg-1",
        reply_text="这是一条需要合规审核的回复正文",
    )
    snapshot = SimpleNamespace(values={"messages": [HumanMessage(content="你好"), AIMessage(id="ai-msg-1", content="回复")]})

    callback_called = False

    async def on_violation(_tid, _rid, _payload):
        nonlocal callback_called
        callback_called = True

    task = coordinator.schedule(
        graph=SimpleNamespace(),  # type: ignore[arg-type]
        config={"configurable": {"thread_id": str(thread_id)}},
        summary=summary,
        snapshot=snapshot,
        review_strategy=AsyncMock(),  # type: ignore[arg-type]
        on_compliance_violation=on_violation,
        user_id=42,
    )
    await task

    assert len(enqueued) == 1
    assert enqueued[0]["user_id"] == 42
    assert enqueued[0]["run_id"] == "run-comp-1"
    assert callback_called is False


@pytest.mark.asyncio
async def test_handle_chat_compliance_check_full_closure_violation_and_approved():
    thread_id = uuid4()
    gate = RunGate(InMemoryRunGateBackend())
    published_events: list[tuple[int, str, dict]] = []

    class FakeThreadEvents:
        async def publish(self, user_id: int, event: str, data: dict):
            published_events.append((user_id, event, data))

    updated_states: list[dict] = []

    class FakeGraph:
        def __init__(self):
            self.nodes = {"normal"}

        async def aget_state(self, config):
            return SimpleNamespace(
                values={
                    "messages": [
                        HumanMessage(content="敏感问题"),
                        AIMessage(id="msg-target-1", content="违规回复正文"),
                    ]
                },
                next=(),
                metadata={},
            )

        async def aupdate_state(self, config, values, as_node=None):
            updated_states.append({"config": config, "values": values, "as_node": as_node})

    captured_models: list[object] = []

    class ViolatingStrategy:
        async def __call__(self, **kwargs):
            captured_models.append(kwargs["model"])
            return ReviewDecision(
                passed=False,
                comment="命中违规条款",
                violated_rules=["规则A"],
                replacement_reply="该内容已拦截",
            )

    handler = make_chat_compliance_handler(
        review_strategy=ViolatingStrategy(),  # type: ignore[arg-type]
        graph=FakeGraph(),  # type: ignore[arg-type]
        gate=gate,
        thread_events=FakeThreadEvents(),  # type: ignore[arg-type]
        model_defaults=lambda uid: {"reviewer": f"rev-model-{uid}"},
    )

    await handler(
        EventMessage(
            event_key="chat.compliance:run-v1:msg-target-1",
            routing_key=ROUTING_CHAT_COMPLIANCE_CHECK,
            payload={
                "run_id": "run-v1",
                "thread_id": str(thread_id),
                "user_id": 7,
                "user_query": "敏感问题",
                "reply_text": "违规回复正文",
                "target_message_id": "msg-target-1",
                "conversation_history": ["用户：上一轮", ["助手", "旧回复"]],
            },
        )
    )

    # 1. 还原了 AgentRuntimeContext(user_id=7, default_models={'reviewer': 'rev-model-7'})
    assert len(captured_models) == 1
    assert getattr(captured_models[0], "user_id") == 7
    assert getattr(captured_models[0], "model_id") == "rev-model-7"

    # 2. 已争抢 RunGate 回写 Checkpointer（违规替换消息）
    assert len(updated_states) == 1
    assert updated_states[0]["values"]["review_passed"] is False
    assert await gate.is_active(thread_id) is False  # 写锁已正常释放

    # 3. 已通过 ThreadEventBus 发布 compliance_violation 通知前端替换
    assert len(published_events) == 1
    uid, evt_name, evt_data = published_events[0]
    assert uid == 7
    assert evt_name == "compliance_violation"
    assert evt_data["thread_id"] == str(thread_id)
    assert evt_data["run_id"] == "run-v1"
    assert evt_data["message_id"] == "msg-target-1"
    assert evt_data["violated_rules"] == ["规则A"]

    # 4. 审核通过路径：回写 persist_turn_approved，不发布 compliance_violation
    updated_states.clear()
    published_events.clear()

    class ApprovingStrategy:
        async def __call__(self, **kwargs):
            return ReviewDecision(passed=True, comment="合规通过")

    await handle_chat_compliance_check(
        EventMessage(
            event_key="chat.compliance:run-ok:msg-target-1",
            routing_key=ROUTING_CHAT_COMPLIANCE_CHECK,
            payload={
                "run_id": "run-ok",
                "thread_id": str(thread_id),
                "user_id": 7,
                "user_query": "普通问题",
                "reply_text": "正常回复",
                "target_message_id": "msg-target-1",
            },
        ),
        review_strategy=ApprovingStrategy(),  # type: ignore[arg-type]
        graph=FakeGraph(),  # type: ignore[arg-type]
        gate=gate,
        thread_events=FakeThreadEvents(),  # type: ignore[arg-type]
    )
    assert len(updated_states) == 1
    assert updated_states[0]["values"]["review_passed"] is True
    assert published_events == []


# ---------------------------------------------------------------------------
# P0-6 / P1-2 / P1-5: ObjectStorage strict delete, resource.cleanup contract, DB check, GC, SQL/Docker parity
# ---------------------------------------------------------------------------


@pytest.mark.asyncio
async def test_object_storage_raise_on_error_ignores_404_and_raises_others():
    class NotFoundErr(Exception):
        code = "NoSuchKey"

    class Http404Err(Exception):
        status = 404

    class PermissionErr(Exception):
        code = "AccessDenied"

    class FakeMinioClient:
        def __init__(self, exc_to_raise: Exception):
            self._exc = exc_to_raise

        def remove_object(self, bucket, key):
            raise self._exc

        def bucket_exists(self, bucket):
            return True

        def list_objects(self, bucket, prefix="", recursive=True):
            return [SimpleNamespace(object_name=f"{prefix}a.txt")]

    # NoSuchKey / 404 在 raise_on_error=True 时应静默忽略
    await ObjectStorage(client=FakeMinioClient(NotFoundErr())).delete_object(
        "minio://knowledge-documents/a.txt", raise_on_error=True,
    )
    await ObjectStorage(client=FakeMinioClient(Http404Err())).delete_object(
        "minio://knowledge-documents/a.txt", raise_on_error=True,
    )
    await ObjectStorage(client=FakeMinioClient(NotFoundErr())).delete_prefix(
        "_checkpoints/d1/", raise_on_error=True,
    )

    # 非 404 错误：raise_on_error=False 吞掉，raise_on_error=True 抛出
    await ObjectStorage(client=FakeMinioClient(PermissionErr())).delete_object(
        "minio://knowledge-documents/a.txt", raise_on_error=False,
    )
    with pytest.raises(PermissionErr):
        await ObjectStorage(client=FakeMinioClient(PermissionErr())).delete_object(
            "minio://knowledge-documents/a.txt", raise_on_error=True,
        )
    with pytest.raises(PermissionErr):
        await ObjectStorage(client=FakeMinioClient(PermissionErr())).delete_prefix(
            "_checkpoints/d1/", raise_on_error=True,
        )


@pytest.mark.asyncio
async def test_handle_resource_cleanup_unified_contract_and_strict_raise(monkeypatch):
    deleted_vectors: list[tuple[str, str]] = []
    deleted_objects: list[tuple[str, bool]] = []
    deleted_prefixes: list[tuple[str, str | None, bool]] = []

    async def fake_delete_vectors(col: str, expr: str):
        deleted_vectors.append((col, expr))

    class FakeStorage:
        async def delete_object(self, uri: str, *, raise_on_error: bool = False):
            deleted_objects.append((uri, raise_on_error))

        async def delete_prefix(self, prefix: str, *, bucket: str | None = None, raise_on_error: bool = False):
            deleted_prefixes.append((prefix, bucket, raise_on_error))

    monkeypatch.setattr("app.infra.mq.handlers.delete_vectors_for_collection", fake_delete_vectors)
    monkeypatch.setattr("app.infra.mq.handlers.get_object_storage", lambda: FakeStorage())

    # 1. milvus_targets + minio_uris + minio_prefixes（含 minio://bucket/prefix）
    await handle_resource_cleanup(
        EventMessage(
            event_key="cleanup-unified-1",
            routing_key=ROUTING_RESOURCE_CLEANUP_REQUESTED,
            payload={
                "milvus_collections": ["col_1"],
                "milvus_targets": [
                    {"kb_id": "kb-a", "vector_generation": 2},
                    {"kb_id": "kb-b", "collection": "col_2"},
                ],
                "minio_uris": ["minio://voice-models/7/v1.zip"],
                "minio_prefixes": ["_checkpoints/doc-1/", "minio://voice-models/7/"],
            },
        )
    )
    assert deleted_vectors == [
        ("col_1", 'kb_id == "kb-a" and vector_generation == 2'),
        ("col_2", 'kb_id == "kb-b"'),
    ]
    assert deleted_objects == [("minio://voice-models/7/v1.zip", True)]
    assert deleted_prefixes == [
        ("_checkpoints/doc-1/", None, True),
        ("7/", "voice-models", True),
    ]

    # 2. kb_ids + vector_generations（整数代际）
    deleted_vectors.clear()
    await handle_resource_cleanup(
        EventMessage(
            event_key="cleanup-unified-2",
            routing_key=ROUTING_RESOURCE_CLEANUP_REQUESTED,
            payload={
                "milvus_collection": "col_x",
                "kb_ids": ["kb-1", "kb-2"],
                "vector_generations": [1, 2],
            },
        )
    )
    assert deleted_vectors == [
        ("col_x", 'kb_id in ["kb-1", "kb-2"] and vector_generation in [1, 2]'),
    ]


@pytest.mark.asyncio
async def test_cleanup_expired_history_records_batches_outbox_and_consumed(monkeypatch):
    executed_sqls: list[str] = []
    outbox_batches = [2, 1]  # batch_size=2 -> 2 轮结束
    consumed_batches = [2, 0]  # batch_size=2 -> 2 轮结束

    class FakeResult:
        def __init__(self, rowcount: int):
            self.rowcount = rowcount

    class FakeSession:
        async def execute(self, stmt, params=None):
            sql = str(stmt)
            executed_sqls.append(sql)
            if "infra.outbox_events" in sql:
                return FakeResult(outbox_batches.pop(0))
            if "infra.consumed_events" in sql:
                return FakeResult(consumed_batches.pop(0))
            return FakeResult(1)

        async def commit(self):
            pass

    @asynccontextmanager
    async def fake_open_session():
        yield FakeSession()

    monkeypatch.setattr(gc_module, "open_session", fake_open_session)
    summary = await gc_module.cleanup_expired_history_records(retention_days=30, mq_retention_days=14, batch_size=2)
    assert summary == {
        "removed_runs": 1,
        "removed_jobs": 1,
        "removed_outbox": 3,
        "removed_consumed": 2,
    }
    assert sum(1 for sql in executed_sqls if "infra.outbox_events" in sql) == 2
    assert sum(1 for sql in executed_sqls if "infra.consumed_events" in sql) == 2


def test_check_database_includes_infra_mq_tables():
    src = Path(db_module.__file__).read_text(encoding="utf-8")
    assert "'infra.outbox_events'" in src
    assert "'infra.consumed_events'" in src


def test_migration_003_init_schema_and_docker_rabbitmq_hardening_parity():
    repo_root = Path(__file__).resolve().parents[2]
    mig_003 = (repo_root / "deploy/postgres/migrations/003_outbox_and_mq_hardening.sql").read_text(encoding="utf-8")
    init_sql = (repo_root / "deploy/postgres/init/01-schema.sql").read_text(encoding="utf-8")
    rmq_conf = (repo_root / "deploy/rabbitmq/rabbitmq.conf").read_text(encoding="utf-8")
    compose = (repo_root / "deploy/docker-compose.yml").read_text(encoding="utf-8")

    # 迁移与初始化 SQL 一致性（含零物理外键校验）
    for sql in (mig_003, init_sql):
        assert "locked_until" in sql
        assert "'processing'" in sql
        assert "idx_outbox_published_at" in sql
        assert "idx_outbox_processing_lease" in sql
        assert "PRIMARY KEY (consumer, event_key)" in sql
        assert "lease_until" in sql
        assert "idx_consumed_processed_at" in sql
        assert "REFERENCES " not in sql

    assert "vm_memory_high_watermark.relative = 0.6" in rmq_conf
    assert "disk_free_limit.absolute = 2GB" in rmq_conf
    assert "./rabbitmq/rabbitmq.conf:/etc/rabbitmq/rabbitmq.conf:ro" in compose
    assert "check_port_connectivity" in compose


# ---------------------------------------------------------------------------
# CLI: mq_dlq_replay.py (inspect, safe replay, reset-outbox)
# ---------------------------------------------------------------------------


@pytest.mark.asyncio
async def test_mq_dlq_replay_helpers_and_actions(monkeypatch):
    # 1. prepare_replay_headers 剥离旧 CC/BCC/x-death 并重置 x-retry-count=0
    headers = mq_dlq_replay.prepare_replay_headers({
        "CC": ["old.rk"],
        "BCC": ["hidden"],
        "x-death": [{"count": 3}],
        "x-retry-count": 3,
        "x-last-error": "timeout",
        "x-source-queue": QUEUE_RESOURCE_CLEANUP,
    })
    assert "CC" not in headers
    assert "BCC" not in headers
    assert "x-death" not in headers
    assert "x-last-error" not in headers
    assert headers["x-retry-count"] == 0
    assert headers["x-source-queue"] == QUEUE_RESOURCE_CLEANUP

    # 2. resolve_replay_routing_key 优先 x-original-routing-key，其次 x-source-queue
    assert mq_dlq_replay.resolve_replay_routing_key({"x-source-queue": QUEUE_CHAT_COMPLIANCE}) == ROUTING_CHAT_COMPLIANCE_CHECK
    assert mq_dlq_replay.resolve_replay_routing_key({"x-original-routing-key": "custom.rk"}) == "custom.rk"

    # 3. replay_dlq 按 x-source-queue 过滤并重放
    fake_pika, connections = _build_fake_aio_pika()
    monkeypatch.setitem(sys.modules, "aio_pika", fake_pika)

    class FakeDlqIncoming:
        def __init__(self, mid: str, source_queue: str):
            self.message_id = mid
            self.body = b'{"ok":true}'
            self.content_type = "application/json"
            self.routing_key = DLQ_ROUTING_KEY
            self.headers = {
                "x-source-queue": source_queue,
                "x-retry-count": 3,
                "CC": ["dirty.rk"],
                "x-death": [{"count": 3}],
            }
            self.acked = False
            self.nacked = False

        async def ack(self):
            self.acked = True

        async def nack(self, *, requeue: bool = True):
            self.nacked = requeue

    m1 = FakeDlqIncoming("dlq-1", QUEUE_RESOURCE_CLEANUP)
    m2 = FakeDlqIncoming("dlq-2", QUEUE_CHAT_COMPLIANCE)

    orig_connect = fake_pika.connect_robust

    async def seeded_connect(url: str, **kwargs):
        conn = await orig_connect(url, **kwargs)
        orig_ch = conn.channel

        async def seeded_channel(**ch_kw):
            ch = await orig_ch(**ch_kw)
            q = await ch.declare_queue(DLQ_QUEUE, durable=True)
            q.messages.extend([m1, m2])
            return ch

        conn.channel = seeded_channel
        return conn

    fake_pika.connect_robust = seeded_connect

    res = await mq_dlq_replay.replay_dlq(limit=10, source_queue=QUEUE_RESOURCE_CLEANUP, amqp_url="amqp://test/")
    assert res["replayed"] == 1
    assert res["skipped"] == 1
    assert m1.acked is True
    assert m2.acked is False
    assert m2.nacked is True

    events_ex = connections[0].channels[0].exchanges[EVENTS_EXCHANGE]
    assert len(events_ex.published) == 1
    replayed_msg, replayed_rk = events_ex.published[0]
    assert replayed_rk == ROUTING_RESOURCE_CLEANUP_REQUESTED
    assert replayed_msg.headers["x-retry-count"] == 0
    assert "CC" not in replayed_msg.headers
    assert "x-death" not in replayed_msg.headers

    # 4. reset_failed_outbox_events 重置失败记录并触发 NOTIFY
    sqls: list[str] = []

    class FakeResetResult:
        def all(self):
            return [("failed-evt-1",), ("failed-evt-2",)]

    class FakeResetSession:
        async def execute(self, stmt, params=None):
            sqls.append(str(stmt))
            return FakeResetResult()

        async def commit(self):
            pass

    @asynccontextmanager
    async def fake_reset_session_factory():
        yield FakeResetSession()

    reset_res = await mq_dlq_replay.reset_failed_outbox_events(limit=50, session_factory=fake_reset_session_factory)
    assert reset_res["reset_count"] == 2
    assert reset_res["event_keys"] == ["failed-evt-1", "failed-evt-2"]
    assert any("pg_notify" in s for s in sqls)


@pytest.mark.asyncio
async def test_worker_shutdown_drains_broker_and_closes_redis(monkeypatch):
    import app.worker as worker_mod

    call_order: list[str] = []

    class FakeBroker:
        def __init__(self, *args, **kwargs):
            pass

        async def connect(self):
            call_order.append("broker.connect")

        async def close(self):
            call_order.append("broker.close")

    class FakeRelay:
        def __init__(self, *args, **kwargs):
            pass

        async def run_forever(self, stop):
            try:
                await asyncio.sleep(60)
            except asyncio.CancelledError:
                call_order.append("relay.cancelled")
                raise

    monkeypatch.setattr(settings.rabbitmq, "enabled", True)
    monkeypatch.setattr(worker_mod, "configure_logging", lambda *_a, **_kw: None)
    monkeypatch.setattr(worker_mod, "check_database", AsyncMock())
    monkeypatch.setattr(worker_mod, "init_checkpointer", AsyncMock(return_value=object()))
    monkeypatch.setattr(worker_mod, "build_main_graph", lambda *_a, **_kw: object())
    monkeypatch.setattr(worker_mod, "RabbitMqBroker", FakeBroker)
    monkeypatch.setattr(worker_mod, "OutboxRelay", FakeRelay)
    monkeypatch.setattr(worker_mod, "register_mq_consumers", AsyncMock())
    monkeypatch.setattr(worker_mod, "run_ingestion_worker", AsyncMock())
    monkeypatch.setattr(worker_mod, "close_checkpointer", AsyncMock(side_effect=lambda: call_order.append("close_checkpointer")))
    monkeypatch.setattr(worker_mod, "close_redis", AsyncMock(side_effect=lambda: call_order.append("close_redis")))
    monkeypatch.setattr(worker_mod.model_registry, "aclose", AsyncMock(side_effect=lambda: call_order.append("model_registry.aclose")))
    monkeypatch.setattr(worker_mod, "close_milvus_store", lambda: call_order.append("close_milvus_store"))
    monkeypatch.setattr(worker_mod, "close_database", AsyncMock(side_effect=lambda: call_order.append("close_database")))

    await worker_mod.main()

    assert "broker.close" in call_order
    assert "close_redis" in call_order
    assert call_order.index("broker.close") < call_order.index("close_checkpointer")
    assert call_order.index("broker.close") < call_order.index("close_redis")
    assert call_order.index("close_redis") < call_order.index("close_database")
