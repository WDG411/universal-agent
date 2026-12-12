"""定时垃圾数据清理单测：覆盖超时语音临时文件、缓存 LRU、MinIO 孤儿对象/宽限期保护与历史记录清理。"""

from __future__ import annotations

from contextlib import asynccontextmanager
from datetime import datetime, timedelta, timezone
import os
from pathlib import Path
import time
from types import SimpleNamespace
from unittest.mock import AsyncMock
from uuid import uuid4

import pytest

from app.infra import garbage_collector as gc_mod
from app.infra.object_storage import ObjectStorage, build_minio_uri


@pytest.mark.asyncio
async def test_cleanup_stale_voice_files_removes_old_tmp_and_enforces_lru(tmp_path: Path):
    tmp_root = tmp_path / "tmp"
    cache_root = tmp_path / "cache"
    tmp_root.mkdir()

    old_tmp = tmp_root / "crashed_export"
    old_tmp.mkdir()
    (old_tmp / "voice.zip").write_bytes(b"old")
    old_ts = time.time() - 10 * 3600
    os.utime(old_tmp, (old_ts, old_ts))

    fresh_tmp = tmp_root / "active_export"
    fresh_tmp.mkdir()
    (fresh_tmp / "voice.zip").write_bytes(b"fresh")

    old_cache = cache_root / "1" / "v_old"
    new_cache = cache_root / "1" / "v_new"
    old_cache.mkdir(parents=True)
    new_cache.mkdir(parents=True)
    (old_cache / "a.bin").write_bytes(b"x" * 1000)
    (new_cache / "b.bin").write_bytes(b"x" * 1000)
    os.utime(old_cache, (old_ts, old_ts))

    res = await gc_mod.cleanup_stale_voice_files(
        tmp_root=tmp_root,
        cache_root=cache_root,
        tmp_max_age_seconds=6 * 3600,
        cache_max_bytes=1500,
    )
    assert res == {"removed_tmp": 1, "evicted_cache": 1}
    assert not old_tmp.exists()
    assert fresh_tmp.exists()
    assert not old_cache.exists()
    assert new_cache.exists()


@pytest.mark.asyncio
async def test_cleanup_orphan_minio_objects_respects_grace_period_and_references(monkeypatch):
    now = datetime.now(timezone.utc)
    old_time = now - timedelta(hours=30)
    recent_time = now - timedelta(hours=2)

    active_doc_id = uuid4()
    ready_doc_id = uuid4()
    orphan_doc_id = uuid4()
    active_voice_id = uuid4()

    kb_bucket = "knowledge-documents"
    voice_bucket = "voice-models"

    objects = {
        kb_bucket: [
            # 有效文档（保留）
            SimpleNamespace(object_name=f"1/kb1/{active_doc_id}.pdf", last_modified=old_time),
            # 孤儿旧文档（应删）
            SimpleNamespace(object_name=f"1/kb1/{orphan_doc_id}.pdf", last_modified=old_time),
            # 刚上传尚未落库的新对象（宽限期内，必须保留）
            SimpleNamespace(object_name="1/kb1/in_flight.pdf", last_modified=recent_time),
            # 处理中文档的断点（保留）
            SimpleNamespace(object_name=f"_checkpoints/{active_doc_id}/pages.txt", last_modified=old_time),
            # 已就绪文档的旧断点（应删）
            SimpleNamespace(object_name=f"_checkpoints/{ready_doc_id}/parsed.md", last_modified=old_time),
        ],
        voice_bucket: [
            SimpleNamespace(object_name=f"1/{active_voice_id}.zip", last_modified=old_time),
            SimpleNamespace(object_name="1/orphan_voice.zip", last_modified=old_time),
            SimpleNamespace(object_name="1/uploading_voice.zip", last_modified=recent_time),
        ],
    }
    removed: list[tuple[str, str]] = []

    class FakeClient:
        def bucket_exists(self, bucket: str) -> bool:
            return bucket in objects

        def list_objects(self, bucket: str, recursive: bool = True):
            return list(objects.get(bucket, []))

        def remove_object(self, bucket: str, key: str) -> None:
            removed.append((bucket, key))

    class FakeResult:
        def __init__(self, rows):
            self._rows = rows

        def all(self):
            return self._rows

    class FakeSession:
        def __init__(self) -> None:
            self._calls = 0

        async def execute(self, _stmt):
            self._calls += 1
            if self._calls == 1:
                return FakeResult([
                    (active_doc_id, build_minio_uri(kb_bucket, f"1/kb1/{active_doc_id}.pdf"), "processing"),
                    (ready_doc_id, build_minio_uri(kb_bucket, f"1/kb1/{ready_doc_id}.pdf"), "ready"),
                ])
            return FakeResult([
                (build_minio_uri(voice_bucket, f"1/{active_voice_id}.zip"),),
            ])

    @asynccontextmanager
    async def fake_open_session():
        yield FakeSession()

    monkeypatch.setattr(gc_mod, "open_session", fake_open_session)
    res = await gc_mod.cleanup_orphan_minio_objects(storage=ObjectStorage(client=FakeClient()), grace_hours=24)

    assert res == {"removed_kb": 1, "removed_checkpoints": 1, "removed_voices": 1}
    assert set(removed) == {
        (kb_bucket, f"1/kb1/{orphan_doc_id}.pdf"),
        (kb_bucket, f"_checkpoints/{ready_doc_id}/parsed.md"),
        (voice_bucket, "1/orphan_voice.zip"),
    }


@pytest.mark.asyncio
async def test_cleanup_expired_history_records_commits_deletions(monkeypatch):
    class FakeSession:
        def __init__(self) -> None:
            self.committed = False
            self.calls = 0

        async def execute(self, _stmt, _params):
            self.calls += 1
            counts = {1: 5, 2: 3, 3: 7, 4: 4}
            return SimpleNamespace(rowcount=counts.get(self.calls, 0))

        async def commit(self) -> None:
            self.committed = True

    session = FakeSession()

    @asynccontextmanager
    async def fake_open_session():
        yield session

    monkeypatch.setattr(gc_mod, "open_session", fake_open_session)
    res = await gc_mod.cleanup_expired_history_records(retention_days=30)
    assert res == {
        "removed_runs": 5,
        "removed_jobs": 3,
        "removed_outbox": 7,
        "removed_consumed": 4,
    }
    assert session.committed is True
