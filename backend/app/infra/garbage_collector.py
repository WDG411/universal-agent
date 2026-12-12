"""周期性垃圾数据清理任务（挂接至 PeriodicMaintenanceRunner，每小时自动巡检）：

1. 清理残留语音临时目录（VOICE_STORAGE_DIR/tmp，超过 6 小时）与巡检音色缓存 LRU 容量上限；
2. 清理 MinIO 孤儿对象（knowledge-documents 孤儿原文、已就绪/已删文档的 _checkpoints/ 断点、voice-models 孤儿音色包；
   带 24 小时宽限期，绝不误删正在上传中的文件）；
3. 清理超过 30 天的历史运行记录（conversation.run_attempts）与非最新历史入库记录（knowledge.ingestion_jobs）。
"""

from __future__ import annotations

import asyncio
from datetime import datetime, timedelta, timezone
from pathlib import Path
import shutil
import time
from typing import Any

from sqlalchemy import text

from app.core.config import settings
from app.core.logging import get_logger
from app.infra.database import open_session
from app.infra.object_storage import (
    ObjectStorage,
    get_object_storage,
    is_minio_uri,
    parse_minio_uri,
)
from app.infra.speech import remove_onnx_voice_dir

logger = get_logger(__name__)

VOICE_TMP_MAX_AGE_SECONDS = 6 * 3600
MINIO_ORPHAN_GRACE_HOURS = 24
HISTORY_RETENTION_DAYS = 30
MQ_HISTORY_RETENTION_DAYS = 14
MQ_HISTORY_DELETE_BATCH_SIZE = 1000
_CHECKPOINT_PREFIX = "_checkpoints/"
_SYSTEM_VOICE_PREFIX = "system/"


def _cleanup_stale_tmp_sync(tmp_root: Path, max_age_seconds: float) -> int:
    if not tmp_root.is_dir():
        return 0
    cutoff = time.time() - max_age_seconds
    removed = 0
    for entry in list(tmp_root.iterdir()):
        try:
            mtime = entry.stat().st_mtime
        except OSError:
            continue
        if mtime >= cutoff:
            continue
        try:
            if entry.is_dir():
                shutil.rmtree(entry, ignore_errors=True)
            else:
                entry.unlink(missing_ok=True)
            removed += 1
        except OSError:
            continue
    return removed


def _dir_size_bytes(root: Path) -> int:
    total = 0
    if not root.exists():
        return 0
    for item in root.rglob("*"):
        if item.is_file():
            try:
                total += item.stat().st_size
            except OSError:
                continue
    return total


def enforce_voice_cache_limit(cache_root: Path, max_bytes: int, *, keep_dir: Path | None = None) -> int:
    """按最近访问时间（mtime）淘汰超出容量上限的音色缓存目录，避免磁盘无限增长；返回淘汰目录数。"""
    if not cache_root.is_dir() or max_bytes <= 0:
        return 0
    keep_resolved = keep_dir.resolve() if keep_dir is not None else None
    entries: list[tuple[float, int, Path]] = []
    total = 0
    for user_dir in cache_root.iterdir():
        if not user_dir.is_dir():
            continue
        for voice_dir in user_dir.iterdir():
            if not voice_dir.is_dir() or voice_dir.name.startswith("."):
                continue
            size = _dir_size_bytes(voice_dir)
            total += size
            try:
                mtime = voice_dir.stat().st_mtime
            except OSError:
                mtime = 0.0
            entries.append((mtime, size, voice_dir))
    if total <= max_bytes:
        return 0
    entries.sort(key=lambda item: item[0])
    evicted = 0
    for _, size, voice_dir in entries:
        if total <= max_bytes:
            break
        if keep_resolved is not None and voice_dir.resolve() == keep_resolved:
            continue
        remove_onnx_voice_dir(voice_dir)
        total -= size
        evicted += 1
        logger.info("已按 LRU 淘汰过期音色缓存", voice_dir=str(voice_dir), freed_bytes=size)
    return evicted


def _enforce_cache_lru_sync(cache_root: Path, max_bytes: int) -> int:
    return enforce_voice_cache_limit(cache_root, max_bytes)


async def cleanup_stale_voice_files(
    *,
    tmp_root: Path | None = None,
    cache_root: Path | None = None,
    tmp_max_age_seconds: float = VOICE_TMP_MAX_AGE_SECONDS,
    cache_max_bytes: int | None = None,
) -> dict[str, int]:
    """清理超时的语音临时文件并巡检音色缓存 LRU 上限。"""
    target_tmp = tmp_root or settings.voice.tmp_path
    target_cache = cache_root or (settings.voice.storage_path / "cache")
    limit_bytes = settings.voice.cache_max_bytes if cache_max_bytes is None else cache_max_bytes

    removed_tmp = await asyncio.to_thread(_cleanup_stale_tmp_sync, target_tmp, tmp_max_age_seconds)
    evicted_cache = await asyncio.to_thread(_enforce_cache_lru_sync, target_cache, limit_bytes)
    if removed_tmp or evicted_cache:
        logger.info("定时清理语音临时文件与缓存完成", removed_tmp=removed_tmp, evicted_cache=evicted_cache)
    return {"removed_tmp": removed_tmp, "evicted_cache": evicted_cache}


def _is_older_than_cutoff(last_modified: Any, cutoff: datetime) -> bool:
    if not isinstance(last_modified, datetime):
        return False
    dt = last_modified if last_modified.tzinfo is not None else last_modified.replace(tzinfo=timezone.utc)
    return dt < cutoff


def _list_bucket_objects_sync(storage: ObjectStorage, bucket: str) -> list[tuple[str, Any]]:
    client = storage._get_client()
    if not client.bucket_exists(bucket):
        return []
    items: list[tuple[str, Any]] = []
    for obj in client.list_objects(bucket, recursive=True):
        name = getattr(obj, "object_name", None)
        if name:
            items.append((str(name), getattr(obj, "last_modified", None)))
    return items


async def cleanup_orphan_minio_objects(
    *,
    storage: ObjectStorage | None = None,
    grace_hours: int = MINIO_ORPHAN_GRACE_HOURS,
) -> dict[str, int]:
    """清理超过宽限期且不再被数据库引用的 MinIO 孤儿对象与已完成文档的解析断点。"""
    store = storage or get_object_storage()
    cutoff = datetime.now(timezone.utc) - timedelta(hours=grace_hours)
    kb_bucket = settings.minio.knowledge_bucket
    voice_bucket = settings.minio.voice_bucket

    async with open_session() as session:
        doc_rows = (
            await session.execute(text("SELECT id, storage_path, status FROM knowledge.documents"))
        ).all()
        voice_rows = (
            await session.execute(text("SELECT upstream_voice_id FROM identity.voice_profiles"))
        ).all()

    referenced_kb_keys: set[str] = set()
    active_checkpoint_doc_ids: set[str] = set()
    for doc_id, storage_path, status in doc_rows:
        if isinstance(storage_path, str) and is_minio_uri(storage_path):
            bucket, key = parse_minio_uri(storage_path)
            if bucket == kb_bucket:
                referenced_kb_keys.add(key)
        if status in ("processing", "failed"):
            active_checkpoint_doc_ids.add(str(doc_id))

    referenced_voice_keys: set[str] = set()
    for (upstream_id,) in voice_rows:
        if isinstance(upstream_id, str) and is_minio_uri(upstream_id):
            bucket, key = parse_minio_uri(upstream_id)
            if bucket == voice_bucket:
                referenced_voice_keys.add(key)

    removed_kb = 0
    removed_checkpoints = 0
    removed_voices = 0

    kb_checkpoint_keys: list[str] = []
    kb_orphan_keys: list[str] = []
    kb_objects = await asyncio.to_thread(_list_bucket_objects_sync, store, kb_bucket)
    for key, last_modified in kb_objects:
        if not _is_older_than_cutoff(last_modified, cutoff):
            continue
        if key.startswith(_CHECKPOINT_PREFIX):
            doc_part = key[len(_CHECKPOINT_PREFIX):].split("/", 1)[0]
            if doc_part not in active_checkpoint_doc_ids:
                kb_checkpoint_keys.append(key)
        elif key not in referenced_kb_keys:
            kb_orphan_keys.append(key)

    if kb_checkpoint_keys:
        removed_checkpoints = await asyncio.to_thread(store.remove_objects_batch_sync, kb_bucket, kb_checkpoint_keys)
    if kb_orphan_keys:
        removed_kb = await asyncio.to_thread(store.remove_objects_batch_sync, kb_bucket, kb_orphan_keys)

    voice_orphan_keys: list[str] = []
    voice_objects = await asyncio.to_thread(_list_bucket_objects_sync, store, voice_bucket)
    for key, last_modified in voice_objects:
        if key.startswith(_SYSTEM_VOICE_PREFIX):
            continue
        if not _is_older_than_cutoff(last_modified, cutoff):
            continue
        if key not in referenced_voice_keys:
            voice_orphan_keys.append(key)

    if voice_orphan_keys:
        removed_voices = await asyncio.to_thread(store.remove_objects_batch_sync, voice_bucket, voice_orphan_keys)

    if removed_kb or removed_checkpoints or removed_voices:
        logger.info(
            "定时清理 MinIO 孤儿对象完成",
            removed_kb=removed_kb,
            removed_checkpoints=removed_checkpoints,
            removed_voices=removed_voices,
        )
    return {
        "removed_kb": removed_kb,
        "removed_checkpoints": removed_checkpoints,
        "removed_voices": removed_voices,
    }


async def cleanup_expired_history_records(
    *,
    retention_days: int = HISTORY_RETENTION_DAYS,
    mq_retention_days: int = MQ_HISTORY_RETENTION_DAYS,
    batch_size: int = MQ_HISTORY_DELETE_BATCH_SIZE,
) -> dict[str, int]:
    """清理超过保留期的历史运行尝试、非最新入库任务以及超过 14 天的 Outbox/Consumed 历史表记录。"""
    now = datetime.now(timezone.utc)
    cutoff = now - timedelta(days=retention_days)
    mq_cutoff = now - timedelta(days=mq_retention_days)
    effective_batch = max(1, int(batch_size))

    async with open_session() as session:
        run_res = await session.execute(
            text(
                "DELETE FROM conversation.run_attempts "
                "WHERE status IN ('completed', 'interrupted', 'cancelled', 'error') "
                "AND finished_at IS NOT NULL AND finished_at < :cutoff"
            ),
            {"cutoff": cutoff},
        )
        job_res = await session.execute(
            text(
                "DELETE FROM knowledge.ingestion_jobs "
                "WHERE status IN ('succeeded', 'failed') "
                "AND finished_at IS NOT NULL AND finished_at < :cutoff "
                "AND id NOT IN ("
                "  SELECT MAX(id) FROM knowledge.ingestion_jobs GROUP BY doc_id"
                ")"
            ),
            {"cutoff": cutoff},
        )
        await session.commit()

    removed_outbox = 0
    while True:
        async with open_session() as session:
            outbox_res = await session.execute(
                text(
                    "DELETE FROM infra.outbox_events "
                    "WHERE id IN ("
                    "  SELECT id FROM infra.outbox_events "
                    "  WHERE status = 'published' AND published_at IS NOT NULL AND published_at < :mq_cutoff "
                    "  LIMIT :batch_size"
                    ")"
                ),
                {"mq_cutoff": mq_cutoff, "batch_size": effective_batch},
            )
            await session.commit()
        deleted = int(outbox_res.rowcount or 0)
        removed_outbox += deleted
        if deleted < effective_batch:
            break

    removed_consumed = 0
    while True:
        async with open_session() as session:
            consumed_res = await session.execute(
                text(
                    "DELETE FROM infra.consumed_events "
                    "WHERE ctid IN ("
                    "  SELECT ctid FROM infra.consumed_events "
                    "  WHERE status = 'completed' AND processed_at < :mq_cutoff "
                    "  LIMIT :batch_size"
                    ")"
                ),
                {"mq_cutoff": mq_cutoff, "batch_size": effective_batch},
            )
            await session.commit()
        deleted = int(consumed_res.rowcount or 0)
        removed_consumed += deleted
        if deleted < effective_batch:
            break

    removed_runs = int(run_res.rowcount or 0)
    removed_jobs = int(job_res.rowcount or 0)
    if removed_runs or removed_jobs or removed_outbox or removed_consumed:
        logger.info(
            "定时清理过期历史记录完成",
            removed_runs=removed_runs,
            removed_jobs=removed_jobs,
            removed_outbox=removed_outbox,
            removed_consumed=removed_consumed,
        )
    return {
        "removed_runs": removed_runs,
        "removed_jobs": removed_jobs,
        "removed_outbox": removed_outbox,
        "removed_consumed": removed_consumed,
    }
