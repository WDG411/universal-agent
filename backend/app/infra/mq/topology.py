# RabbitMQ 拓扑常量、阶梯重试延迟队列、Alternate Exchange 与路由决策纯函数。

from __future__ import annotations

from dataclasses import dataclass

# 交换机名称（全部 durable=True）
EVENTS_EXCHANGE = "agent.events"
RETRY_EXCHANGE = "agent.retry"
DLX_EXCHANGE = "agent.dlx"
AE_EXCHANGE = "agent.ae"

# 死信队列与路由键
DLQ_QUEUE = "agent.dlq"
DLQ_ROUTING_KEY = "dlq"

# 业务队列名称（全部 durable=True）
QUEUE_RESOURCE_CLEANUP = "q.resource.cleanup"
QUEUE_KNOWLEDGE_INGEST = "q.knowledge.ingest"
QUEUE_CHAT_COMPLIANCE = "q.chat.compliance"

# 业务队列绑定路由模式（Topic Exchange）
ROUTING_RESOURCE_CLEANUP_PATTERN = "resource.cleanup.#"
ROUTING_KNOWLEDGE_INGEST_PATTERN = "knowledge.ingest.#"
ROUTING_CHAT_COMPLIANCE_PATTERN = "chat.compliance.#"

# 标准发布路由键
ROUTING_RESOURCE_CLEANUP_REQUESTED = "resource.cleanup.requested"
ROUTING_KNOWLEDGE_INGEST_REQUESTED = "knowledge.ingest.requested"
ROUTING_CHAT_COMPLIANCE_CHECK = "chat.compliance.check"

QUEUE_DEFAULT_ROUTING_KEYS: dict[str, str] = {
    QUEUE_RESOURCE_CLEANUP: ROUTING_RESOURCE_CLEANUP_REQUESTED,
    QUEUE_KNOWLEDGE_INGEST: ROUTING_KNOWLEDGE_INGEST_REQUESTED,
    QUEUE_CHAT_COMPLIANCE: ROUTING_CHAT_COMPLIANCE_CHECK,
}


@dataclass(frozen=True, slots=True)
class RetryLevel:
    """单个阶梯重试延迟队列定义（TTL 到期后通过 DLX 回流至主业务交换机 agent.events）。"""

    queue_name: str
    routing_key: str
    ttl_ms: int


@dataclass(frozen=True, slots=True)
class BusinessQueueBinding:
    """业务队列与主 Topic 交换机的绑定关系及独立预取并发上限。"""

    queue_name: str
    routing_pattern: str
    prefetch_count: int = 4


# 三级阶梯延迟重试：10s -> 60s -> 300s
RETRY_LEVELS: tuple[RetryLevel, ...] = (
    RetryLevel(queue_name="q.retry.10s", routing_key="retry.10s", ttl_ms=10_000),
    RetryLevel(queue_name="q.retry.60s", routing_key="retry.60s", ttl_ms=60_000),
    RetryLevel(queue_name="q.retry.300s", routing_key="retry.300s", ttl_ms=300_000),
)

BUSINESS_QUEUES: tuple[BusinessQueueBinding, ...] = (
    BusinessQueueBinding(
        queue_name=QUEUE_RESOURCE_CLEANUP,
        routing_pattern=ROUTING_RESOURCE_CLEANUP_PATTERN,
        prefetch_count=4,
    ),
    BusinessQueueBinding(
        queue_name=QUEUE_KNOWLEDGE_INGEST,
        routing_pattern=ROUTING_KNOWLEDGE_INGEST_PATTERN,
        prefetch_count=1,
    ),
    BusinessQueueBinding(
        queue_name=QUEUE_CHAT_COMPLIANCE,
        routing_pattern=ROUTING_CHAT_COMPLIANCE_PATTERN,
        prefetch_count=4,
    ),
)

_QUEUE_PREFETCH_MAP: dict[str, int] = {
    binding.queue_name: binding.prefetch_count for binding in BUSINESS_QUEUES
}


def get_queue_prefetch_count(queue_name: str, *, default: int = 4) -> int:
    """返回指定业务队列的独立 prefetch_count（未登记队列回退到 default）。"""
    return _QUEUE_PREFETCH_MAP.get(queue_name, default)


def select_retry_routing_key(retry_count: int, max_retries: int = 3) -> tuple[str, str]:
    """根据当前已重试次数与最大重试次数，返回下一跳 (exchange, routing_key)。

    - retry_count=0, max_retries=3 -> ("agent.retry", "retry.10s")
    - retry_count=1, max_retries=3 -> ("agent.retry", "retry.60s")
    - retry_count=2, max_retries=3 -> ("agent.retry", "retry.300s")
    - retry_count>=3 (耗尽)        -> ("agent.dlx", "dlq")
    """
    normalized = max(0, retry_count)
    if max_retries <= 0 or normalized >= max_retries:
        return (DLX_EXCHANGE, DLQ_ROUTING_KEY)
    level = RETRY_LEVELS[min(normalized, len(RETRY_LEVELS) - 1)]
    return (RETRY_EXCHANGE, level.routing_key)


def topic_matches(routing_key: str, pattern: str) -> bool:
    """AMQP Topic 路由模式匹配（支持 `*` 单段通配与 `#` 多段通配），供内存 Broker 单测复用。"""
    key_parts = routing_key.split(".") if routing_key else []
    pat_parts = pattern.split(".") if pattern else []

    def _match(ki: int, pi: int) -> bool:
        if pi == len(pat_parts):
            return ki == len(key_parts)
        token = pat_parts[pi]
        if token == "#":
            if _match(ki, pi + 1):
                return True
            if ki < len(key_parts):
                return _match(ki + 1, pi)
            return False
        if ki == len(key_parts):
            return False
        if token == "*" or token == key_parts[ki]:
            return _match(ki + 1, pi + 1)
        return False

    return _match(0, 0)
