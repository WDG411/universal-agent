"""自有音色模型包持久化与本地可重建缓存存储（VoicePackageStore）。

对外仅暴露 4 个高内聚方法（import_archive / open_download / ensure_runtime_dir / cleanup），
将 MinIO 上传下载、磁盘临时目录隔离（避开 /tmp tmpfs）、安全解压校验与 LRU 缓存淘汰全部封装在内部。
"""

from __future__ import annotations

import asyncio
from collections.abc import AsyncGenerator, Callable
from contextlib import asynccontextmanager
from functools import partial
import os
from pathlib import Path
import re
import shutil
from tempfile import mkdtemp
from typing import BinaryIO
from uuid import UUID, uuid4
from weakref import WeakValueDictionary

from anyio import to_thread

from app.core.config import settings
from app.core.exceptions import ApplicationError
from app.core.logging import get_logger
from app.infra.garbage_collector import enforce_voice_cache_limit
from app.infra.object_storage import get_object_storage, is_minio_uri, make_voice_object_key
from app.infra.speech import (
    VOICE_PACKAGE_REGISTRY,
    DetectedVoicePackage,
    SpeechInputError,
    SpeechProviderError,
    clear_gptsovits_asset_cache,
    extract_voice_zip,
    remove_onnx_voice_dir,
)

from .repository import VoiceProfile

logger = get_logger(__name__)


def _speech_error(error: SpeechProviderError) -> ApplicationError:
    if isinstance(error, SpeechInputError):
        return ApplicationError(str(error), status_code=422, code="INVALID_SPEECH_INPUT")
    return ApplicationError(str(error), status_code=502, code="SPEECH_UPSTREAM_ERROR")


def cached_voice_dir(user_id: int, voice_id: UUID) -> Path:
    return settings.voice.storage_path / "cache" / str(user_id) / str(voice_id)


def ensure_voice_tmp_dir() -> Path:
    tmp_dir = settings.voice.tmp_path
    tmp_dir.mkdir(parents=True, exist_ok=True)
    return tmp_dir


def _extract_and_swap_atomic(
    archive: Path,
    cache_dir: Path,
    *,
    max_uncompressed_bytes: int,
    max_single_file_bytes: int,
    max_files: int,
) -> Path:
    """先解压至同级隐藏临时目录，校验完整后再原子 rename 切换至 cache_dir。"""
    cache_dir.parent.mkdir(parents=True, exist_ok=True)
    staged_dir = Path(mkdtemp(prefix=f".{cache_dir.name}.staging-", dir=str(cache_dir.parent)))
    old_dir: Path | None = None
    try:
        extract_voice_zip(
            archive,
            staged_dir,
            max_uncompressed_bytes=max_uncompressed_bytes,
            max_single_file_bytes=max_single_file_bytes,
            max_files=max_files,
        )
        if cache_dir.exists():
            old_dir = cache_dir.with_name(f".{cache_dir.name}.old-{uuid4().hex[:8]}")
            cache_dir.rename(old_dir)
        staged_dir.rename(cache_dir)
        clear_gptsovits_asset_cache(cache_dir)
        return cache_dir
    except Exception:
        shutil.rmtree(staged_dir, ignore_errors=True)
        if old_dir is not None and old_dir.exists() and not cache_dir.exists():
            try:
                old_dir.rename(cache_dir)
            except OSError:
                pass
        raise
    finally:
        if old_dir is not None and old_dir.exists():
            shutil.rmtree(old_dir, ignore_errors=True)


class VoicePackageStore:
    """自有音色包资产存储与运行时缓存管理器。"""

    def __init__(self, *, get_storage: Callable[[], object] | None = None) -> None:
        self._get_storage = get_storage or get_object_storage
        self._extract_locks: WeakValueDictionary[tuple[int, UUID], asyncio.Lock] = WeakValueDictionary()

    def _get_extract_lock(self, key: tuple[int, UUID]) -> asyncio.Lock:
        lock = self._extract_locks.get(key)
        if lock is None:
            lock = asyncio.Lock()
            self._extract_locks[key] = lock
        return lock

    async def import_archive(
        self,
        user_id: int,
        voice_id: UUID,
        archive: bytes | BinaryIO,
    ) -> tuple[DetectedVoicePackage, str]:
        """自动识别引擎类型并安全校验，随后将压缩包持久化存入 MinIO。"""
        try:
            detected = await to_thread.run_sync(VOICE_PACKAGE_REGISTRY.inspect_and_validate, archive)
        except SpeechProviderError as exc:
            raise _speech_error(exc) from exc

        storage = self._get_storage()
        object_key = make_voice_object_key(user_id, voice_id, ".zip")
        bucket = settings.minio.voice_bucket
        if isinstance(archive, bytes):
            minio_uri = await storage.put_bytes(object_key, archive, content_type="application/zip", bucket=bucket)
        else:
            minio_uri = await storage.put_stream(object_key, archive, content_type="application/zip", bucket=bucket)
        return detected, minio_uri

    @asynccontextmanager
    async def open_download(self, user_id: int, profile: VoiceProfile) -> AsyncGenerator[tuple[str, Path], None]:
        """在响应发送期间保留授权用户的音色 ZIP 临时文件（落磁盘 tmp 目录，退出自动清理）。"""
        del user_id
        safe_name = re.sub(r'[\\/:*?"<>|]+', "_", profile.name).strip() or str(profile.id)
        filename = f"{safe_name}.zip"
        tmp_root = await to_thread.run_sync(ensure_voice_tmp_dir)

        try:
            async with self._get_storage().open_local_copy(
                profile.upstream_voice_id, temp_dir=tmp_root,
            ) as archive:
                yield filename, archive
        except FileNotFoundError as exc:
            raise ApplicationError("音色模型包在对象存储中已丢失", status_code=502, code="SPEECH_UPSTREAM_ERROR") from exc

    @staticmethod
    def _is_cache_ready(cache_dir: Path, model_id: str) -> bool:
        return VOICE_PACKAGE_REGISTRY.is_dir_ready(model_id, cache_dir)

    async def ensure_runtime_dir(self, user_id: int, profile: VoiceProfile) -> Path:
        """为推理引擎准备可重建缓存目录；按 (user_id, voice_id) 单飞加锁，先解压至同级临时目录再原子切换。"""
        cache_dir = cached_voice_dir(user_id, profile.id)
        if self._is_cache_ready(cache_dir, profile.model_id):
            try:
                os.utime(cache_dir, None)
            except OSError:
                pass
            return cache_dir

        async with self._get_extract_lock((user_id, profile.id)):
            if self._is_cache_ready(cache_dir, profile.model_id):
                try:
                    os.utime(cache_dir, None)
                except OSError:
                    pass
                return cache_dir

            handler = VOICE_PACKAGE_REGISTRY.get(profile.model_id)
            tmp_root = await to_thread.run_sync(ensure_voice_tmp_dir)
            try:
                async with self._get_storage().open_local_copy(
                    profile.upstream_voice_id, temp_dir=tmp_root,
                ) as archive:
                    await to_thread.run_sync(partial(
                        _extract_and_swap_atomic,
                        archive,
                        cache_dir,
                        max_uncompressed_bytes=handler.max_uncompressed_bytes if handler else 512 * 1024 * 1024,
                        max_single_file_bytes=handler.max_single_file_bytes if handler else 300 * 1024 * 1024,
                        max_files=handler.max_files if handler else 2000,
                    ))
                await to_thread.run_sync(
                    partial(
                        enforce_voice_cache_limit,
                        settings.voice.storage_path / "cache",
                        settings.voice.cache_max_bytes,
                        keep_dir=cache_dir,
                    )
                )
            except FileNotFoundError as exc:
                raise ApplicationError("音色模型包已丢失，请重新导入", status_code=502, code="SPEECH_UPSTREAM_ERROR") from exc
            except SpeechProviderError as exc:
                raise _speech_error(exc) from exc
            return cache_dir

    async def cleanup(self, user_id: int, voice_id: UUID, upstream_voice_id: str | None) -> None:
        """清理 MinIO 持久化对象、本地可重建缓存目录与进程内单飞解压锁条目。"""
        cache_dir = cached_voice_dir(user_id, voice_id)
        try:
            if upstream_voice_id and is_minio_uri(upstream_voice_id):
                await self._get_storage().delete_object(upstream_voice_id)
            clear_gptsovits_asset_cache(cache_dir)
            await asyncio.to_thread(remove_onnx_voice_dir, cache_dir)
        finally:
            self._extract_locks.pop((user_id, voice_id), None)
