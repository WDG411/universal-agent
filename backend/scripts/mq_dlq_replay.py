#!/usr/bin/env python3
"""RabbitMQ DLQ 样本查看、安全重放与 Outbox 失败记录重置运维 CLI。

用法示例（在 backend/ 目录执行）：
  python scripts/mq_dlq_replay.py inspect --limit 10
  python scripts/mq_dlq_replay.py replay --source-queue q.resource.cleanup --limit 20 --dry-run
  python scripts/mq_dlq_replay.py replay --source-queue q.resource.cleanup --limit 20
  python scripts/mq_dlq_replay.py reset-outbox --limit 100
  python scripts/mq_dlq_replay.py reset-outbox --event-key chat.compliance:run-1:msg-1
"""

from __future__ import annotations

import argparse
import asyncio
import json
from pathlib import Path
import sys
from typing import Any

# 允许直接作为脚本运行（python scripts/mq_dlq_replay.py）时导入 app.*
_BACKEND_ROOT = Path(__file__).resolve().parents[1]
if str(_BACKEND_ROOT) not in sys.path:
    sys.path.insert(0, str(_BACKEND_ROOT))

from sqlalchemy import text

from app.core.config import settings
from app.infra.database import close_database, open_session
from app.infra.mq import (
    DLQ_QUEUE,
    EVENTS_EXCHANGE,
    OUTBOX_NOTIFY_CHANNEL,
    QUEUE_DEFAULT_ROUTING_KEYS,
    sanitize_forward_headers,
)


def resolve_replay_routing_key(raw_headers: dict[str, Any] | None) -> str:
    """优先使用 x-original-routing-key，其次按 x-source-queue 映射默认业务路由键。"""
    headers = raw_headers or {}
    original_rk = str(headers.get("x-original-routing-key") or "").strip()
    if original_rk:
        return original_rk
    source_queue = str(headers.get("x-source-queue") or "").strip()
    if source_queue and source_queue in QUEUE_DEFAULT_ROUTING_KEYS:
        return QUEUE_DEFAULT_ROUTING_KEYS[source_queue]
    raise ValueError(
        f"无法确定重放路由键：缺少 x-original-routing-key 且 x-source-queue={source_queue!r} 未登记默认路由键"
    )


def prepare_replay_headers(raw_headers: dict[str, Any] | None) -> dict[str, Any]:
    """剥离旧 CC/BCC/x-death 路由头并重置 x-retry-count=0，避免重放时二次扇出或立即再次入 DLQ。"""
    cleaned = sanitize_forward_headers(raw_headers)
    cleaned.pop("x-last-error", None)
    cleaned["x-retry-count"] = 0
    return cleaned


def summarize_dlq_message(incoming: Any) -> dict[str, Any]:
    """将单条 DLQ 原始消息整理为便于人工巡检的结构化摘要字典。"""
    raw_headers = dict(getattr(incoming, "headers", None) or {})
    body_bytes = getattr(incoming, "body", b"") or b""
    try:
        payload: Any = json.loads(body_bytes.decode("utf-8"))
    except Exception:
        payload = body_bytes.decode("utf-8", errors="replace")[:500]
    return {
        "message_id": getattr(incoming, "message_id", None),
        "routing_key": getattr(incoming, "routing_key", None),
        "source_queue": raw_headers.get("x-source-queue"),
        "original_routing_key": raw_headers.get("x-original-routing-key"),
        "retry_count": raw_headers.get("x-retry-count"),
        "last_error": raw_headers.get("x-last-error"),
        "payload": payload,
    }


async def inspect_dlq(
    *,
    limit: int = 10,
    amqp_url: str | None = None,
) -> list[dict[str, Any]]:
    """无损抽样查看 agent.dlq 中的死信消息（查看后立即 NACK requeue=True 放回队列）。"""
    import aio_pika

    url = amqp_url or settings.rabbitmq.url
    connection = await aio_pika.connect_robust(
        url,
        heartbeat=settings.rabbitmq.heartbeat,
        timeout=settings.rabbitmq.connect_timeout,
        client_properties={"connection_name": "agent-react-dlq-inspect"},
    )
    samples: list[dict[str, Any]] = []
    fetched: list[Any] = []
    try:
        channel = await connection.channel()
        queue = await channel.declare_queue(DLQ_QUEUE, durable=True)
        for _ in range(max(0, limit)):
            msg = await queue.get(no_ack=False, fail=False)
            if msg is None:
                break
            fetched.append(msg)
            samples.append(summarize_dlq_message(msg))
        for msg in reversed(fetched):
            await msg.nack(requeue=True)
    finally:
        await connection.close()
    return samples


async def replay_dlq(
    *,
    limit: int = 10,
    source_queue: str | None = None,
    dry_run: bool = False,
    amqp_url: str | None = None,
) -> dict[str, Any]:
    """从 agent.dlq 安全重放消息到 agent.events：按 x-source-queue 过滤、剥离旧 CC/BCC/x-death 并重置 x-retry-count=0。"""
    import aio_pika

    url = amqp_url or settings.rabbitmq.url
    connection = await aio_pika.connect_robust(
        url,
        heartbeat=settings.rabbitmq.heartbeat,
        timeout=settings.rabbitmq.connect_timeout,
        client_properties={"connection_name": "agent-react-dlq-replay"},
    )
    replayed = 0
    skipped = 0
    failed = 0
    items: list[dict[str, Any]] = []
    requeue_later: list[Any] = []

    try:
        channel = await connection.channel(publisher_confirms=True)
        dlq = await channel.declare_queue(DLQ_QUEUE, durable=True)
        events_exchange = await channel.get_exchange(EVENTS_EXCHANGE, ensure=False)

        for _ in range(max(0, limit)):
            incoming = await dlq.get(no_ack=False, fail=False)
            if incoming is None:
                break
            raw_headers = dict(getattr(incoming, "headers", None) or {})
            msg_source_queue = str(raw_headers.get("x-source-queue") or "").strip()

            if source_queue and msg_source_queue != source_queue:
                skipped += 1
                requeue_later.append(incoming)
                continue

            try:
                target_rk = resolve_replay_routing_key(raw_headers)
                replay_headers = prepare_replay_headers(raw_headers)
                replay_headers["x-original-routing-key"] = target_rk
            except Exception as exc:
                failed += 1
                requeue_later.append(incoming)
                items.append({
                    "message_id": getattr(incoming, "message_id", None),
                    "source_queue": msg_source_queue,
                    "status": "error",
                    "error": str(exc),
                })
                continue

            if dry_run:
                replayed += 1
                requeue_later.append(incoming)
                items.append({
                    "message_id": getattr(incoming, "message_id", None),
                    "source_queue": msg_source_queue,
                    "target_routing_key": target_rk,
                    "headers": replay_headers,
                    "status": "dry_run",
                })
                continue

            out_msg = aio_pika.Message(
                body=incoming.body,
                content_type=getattr(incoming, "content_type", None) or "application/json",
                delivery_mode=aio_pika.DeliveryMode.PERSISTENT,
                message_id=getattr(incoming, "message_id", None),
                headers=replay_headers,
            )
            await events_exchange.publish(out_msg, routing_key=target_rk)
            await incoming.ack()
            replayed += 1
            items.append({
                "message_id": getattr(incoming, "message_id", None),
                "source_queue": msg_source_queue,
                "target_routing_key": target_rk,
                "status": "replayed",
            })

        for msg in reversed(requeue_later):
            await msg.nack(requeue=True)
    finally:
        await connection.close()

    return {
        "replayed": replayed,
        "skipped": skipped,
        "failed": failed,
        "dry_run": dry_run,
        "items": items,
    }


async def reset_failed_outbox_events(
    *,
    limit: int = 100,
    event_key: str | None = None,
    dry_run: bool = False,
    session_factory: Any = open_session,
) -> dict[str, Any]:
    """将 infra.outbox_events 中 status='failed' 的记录重置为 pending（attempts=0）并发送 NOTIFY 唤醒中继。"""
    async with session_factory() as session:
        if dry_run:
            if event_key:
                res = await session.execute(
                    text(
                        "SELECT event_key, routing_key, attempts, last_error "
                        "FROM infra.outbox_events "
                        "WHERE status = 'failed' AND event_key = :event_key "
                        "LIMIT :limit"
                    ),
                    {"event_key": event_key, "limit": max(1, limit)},
                )
            else:
                res = await session.execute(
                    text(
                        "SELECT event_key, routing_key, attempts, last_error "
                        "FROM infra.outbox_events "
                        "WHERE status = 'failed' "
                        "ORDER BY created_at ASC "
                        "LIMIT :limit"
                    ),
                    {"limit": max(1, limit)},
                )
            rows = [
                {
                    "event_key": row[0],
                    "routing_key": row[1],
                    "attempts": row[2],
                    "last_error": row[3],
                }
                for row in res.all()
            ]
            return {"reset_count": len(rows), "dry_run": True, "events": rows}

        if event_key:
            res = await session.execute(
                text(
                    "UPDATE infra.outbox_events "
                    "SET status = 'pending', attempts = 0, last_error = NULL, "
                    "    locked_until = NULL, available_at = NOW() "
                    "WHERE id IN ("
                    "  SELECT id FROM infra.outbox_events "
                    "  WHERE status = 'failed' AND event_key = :event_key "
                    "  LIMIT :limit"
                    ") "
                    "RETURNING event_key"
                ),
                {"event_key": event_key, "limit": max(1, limit)},
            )
        else:
            res = await session.execute(
                text(
                    "UPDATE infra.outbox_events "
                    "SET status = 'pending', attempts = 0, last_error = NULL, "
                    "    locked_until = NULL, available_at = NOW() "
                    "WHERE id IN ("
                    "  SELECT id FROM infra.outbox_events "
                    "  WHERE status = 'failed' "
                    "  ORDER BY created_at ASC "
                    "  LIMIT :limit"
                    ") "
                    "RETURNING event_key"
                ),
                {"limit": max(1, limit)},
            )
        reset_keys = [row[0] for row in res.all()]
        if reset_keys:
            await session.execute(
                text("SELECT pg_notify(:channel, '')"),
                {"channel": OUTBOX_NOTIFY_CHANNEL},
            )
        await session.commit()
    return {"reset_count": len(reset_keys), "dry_run": False, "event_keys": reset_keys}


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="RabbitMQ DLQ 巡检/安全重放与 Outbox 失败记录重置工具")
    sub = parser.add_subparsers(dest="command", required=True)

    p_inspect = sub.add_parser("inspect", help="无损抽样查看 agent.dlq 中的死信消息")
    p_inspect.add_argument("--limit", type=int, default=10, help="最多查看条数（默认 10）")

    p_replay = sub.add_parser("replay", help="按 x-source-queue 剥离旧 CC 头并重置 x-retry-count=0 安全重放")
    p_replay.add_argument("--limit", type=int, default=10, help="最多处理条数（默认 10）")
    p_replay.add_argument("--source-queue", type=str, default=None, help="仅重放指定来源队列的死信（如 q.resource.cleanup）")
    p_replay.add_argument("--dry-run", action="store_true", help="仅预演输出，不真正重放或 ACK")

    p_reset = sub.add_parser("reset-outbox", help="将 infra.outbox_events(status='failed') 重置为 pending")
    p_reset.add_argument("--limit", type=int, default=100, help="最多重置条数（默认 100）")
    p_reset.add_argument("--event-key", type=str, default=None, help="仅重置指定 event_key")
    p_reset.add_argument("--dry-run", action="store_true", help="仅查看符合条件的失败记录，不执行更新")

    return parser


async def _run_cli(args: argparse.Namespace) -> dict[str, Any] | list[dict[str, Any]]:
    try:
        if args.command == "inspect":
            return await inspect_dlq(limit=args.limit)
        if args.command == "replay":
            return await replay_dlq(
                limit=args.limit,
                source_queue=args.source_queue,
                dry_run=args.dry_run,
            )
        if args.command == "reset-outbox":
            return await reset_failed_outbox_events(
                limit=args.limit,
                event_key=args.event_key,
                dry_run=args.dry_run,
            )
        raise ValueError(f"未知子命令: {args.command}")
    finally:
        await close_database()


def main(argv: list[str] | None = None) -> int:
    parser = _build_parser()
    args = parser.parse_args(argv)
    result = asyncio.run(_run_cli(args))
    print(json.dumps(result, ensure_ascii=False, indent=2, default=str))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
