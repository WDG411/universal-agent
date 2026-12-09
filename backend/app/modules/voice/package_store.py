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
from tempfile import TemporaryDirectory, mkdtemp
from typing import BinaryIO
from uuid import UUID, uuid4

from anyio import to_thread

from app.core.config import settings
from app.core.exceptions import ApplicationError
from app.core.logging import get_logger
from app.infra.object_storage import get_object_storage, is_minio_uri, make_voice_object_key
from app.infra.speech import (
    LOCAL_GPTSOVITS_TTS_MODEL_ID,
    VOICE_PACKAGE_REGISTRY,
    DetectedVoicePackage,
    SpeechInputError,
    SpeechProviderError,
    extract_voice_zip,
    is_gptsovits_dir_ready,
    is_offline_tts_ready,
    remove_onnx_voice_dir,
    write_onnx_voice_zip,
)

from .repository import VoiceProfile

logger = get_logger(__name__)


def _speech_error(error: SpeechProviderError) -> ApplicationError:
    if isinstance(error, SpeechInputError):
        return ApplicationError(str(error), status_code=422, code="INVALID_SPEECH_INPUT")
    return ApplicationError(str(error), status_code=502, code="SPEECH_UPSTREAM_ERROR")


def legacy_local_voice_dir(user_id: int, voice_id: UUID) -> Path:
    return settings.voice.storage_path / "profiles" / str(user_id) / str(voice_id)


def cached_voice_dir(user_id: int, voice_id: UUID) -> Path:
    return settings.voice.storage_path / "cache" / str(user_id) / str(voice_id)


def ensure_voice_tmp_dir() -> Path:
    tmp_dir = settings.voice.tmp_path
    tmp_dir.mkdir(parents=True, exist_ok=True)
    return tmp_dir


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


def enforce_voice_cache_limit(cache_root: Path, max_bytes: int, *, keep_dir: Path | None = None) -> None:
    """按最近访问时间（mtime）淘汰超出容量上限的音色缓存目录，避免磁盘无限增长。"""
    if not cache_root.is_dir() or max_bytes <= 0:
        return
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
        return
    entries.sort(key=lambda item: item[0])
    for _, size, voice_dir in entries:
        if total <= max_bytes:
            break
        if keep_resolved is not None and voice_dir.resolve() == keep_resolved:
            continue
        remove_onnx_voice_dir(voice_dir)
        total -= size
        logger.info("已按 LRU 淘汰过期音色缓存", voice_dir=str(voice_dir), freed_bytes=size)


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
        self._extract_locks: dict[tuple[int, UUID], asyncio.Lock] = {}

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
        safe_name = re.sub(r'[\\/:*?"<>|]+', "_", profile.name).strip() or str(profile.id)
        filename = f"{safe_name}.zip"
        tmp_root = await to_thread.run_sync(ensure_voice_tmp_dir)

        if is_minio_uri(profile.upstream_voice_id):
            try:
                async with self._get_storage().open_local_copy(
                    profile.upstream_voice_id, temp_dir=tmp_root,
                ) as archive:
                    yield filename, archive
            except FileNotFoundError as exc:
                raise ApplicationError("音色模型包在对象存储中已丢失", status_code=502, code="SPEECH_UPSTREAM_ERROR") from exc
            return

        with TemporaryDirectory(prefix="voice_export_", dir=str(tmp_root)) as directory:
            archive = Path(directory) / "voice.zip"
            try:
                await to_thread.run_sync(write_onnx_voice_zip, legacy_local_voice_dir(user_id, profile.id), archive)
            except SpeechProviderError as exc:
                raise _speech_error(exc) from exc
            yield filename, archive

    @staticmethod
    def _is_cache_ready(cache_dir: Path, model_id: str) -> bool:
        return (
            is_gptsovits_dir_ready(cache_dir)
            if model_id == LOCAL_GPTSOVITS_TTS_MODEL_ID
            else is_offline_tts_ready(cache_dir)
        )

    async def ensure_runtime_dir(self, user_id: int, profile: VoiceProfile) -> Path:
        """为推理引擎准备可重建缓存目录；按 (user_id, voice_id) 单飞加锁，先解压至同级临时目录再原子切换。"""
        if not is_minio_uri(profile.upstream_voice_id):
            return legacy_local_voice_dir(user_id, profile.id)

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
        """清理 MinIO 持久化对象与本地可重建缓存/历史目录。"""
        if upstream_voice_id and is_minio_uri(upstream_voice_id):
            await self._get_storage().delete_object(upstream_voice_id)
        await asyncio.to_thread(remove_onnx_voice_dir, cached_voice_dir(user_id, voice_id))
        await asyncio.to_thread(remove_onnx_voice_dir, legacy_local_voice_dir(user_id, voice_id))
