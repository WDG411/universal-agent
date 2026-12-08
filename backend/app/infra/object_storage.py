"""通用对象存储封装（MinIO）：按独立业务桶持久化知识库原始文档与自有语音模型包，平滑兼容存量本地路径。"""

from __future__ import annotations

import asyncio
from collections.abc import AsyncGenerator
from contextlib import asynccontextmanager
import io
from pathlib import Path
import tempfile
import threading
from typing import Any, BinaryIO
from uuid import UUID

from anyio import to_thread

from app.core.config import settings
from app.core.exceptions import ApplicationError
from app.core.logging import get_logger

logger = get_logger(__name__)

MINIO_SCHEME = "minio://"
_NOT_FOUND_CODES = frozenset({"NoSuchKey", "NoSuchBucket", "NoSuchObject"})


def is_minio_uri(storage_path: str) -> bool:
    return storage_path.startswith(MINIO_SCHEME)


def parse_minio_uri(storage_path: str) -> tuple[str, str]:
    """解析 `minio://{bucket}/{object_key}` 为 `(bucket, object_key)`。"""
    if not is_minio_uri(storage_path):
        raise ValueError(f"非 MinIO 存储路径: {storage_path}")
    body = storage_path[len(MINIO_SCHEME):]
    bucket, sep, key = body.partition("/")
    if not sep or not bucket or not key:
        raise ValueError(f"非法的 MinIO 存储路径: {storage_path}")
    return bucket, key


def build_minio_uri(bucket: str, object_key: str) -> str:
    return f"{MINIO_SCHEME}{bucket}/{object_key.lstrip('/')}"


def make_knowledge_object_key(user_id: int, kb_id: UUID, doc_id: UUID, suffix: str) -> str:
    return f"{user_id}/{kb_id}/{doc_id}{suffix.lower()}"


def make_voice_object_key(user_id: int, voice_id: UUID, suffix: str = ".zip") -> str:
    return f"{user_id}/{voice_id}{suffix.lower()}"


def make_checkpoint_prefix(doc_id: UUID) -> str:
    """知识库解析断点在 MinIO 桶中的对象前缀（零本地磁盘持久化）。"""
    return f"_checkpoints/{doc_id}/"


def checkpoint_anchor_for_document(doc_id: UUID, storage_path: str) -> Path:
    """为解析断点检查点提供稳定的本地锚点路径；存量本地路径沿用原文件同级目录，MinIO 文档落入 checkpoints 子目录。"""
    if is_minio_uri(storage_path):
        return settings.rag.storage_path / "checkpoints" / f"{doc_id}.src"
    return Path(storage_path)


class ObjectStorage:
    """通用 MinIO 对象存储客户端（线程安全懒加载，按业务桶隔离，兼容存量本地路径）。"""

    def __init__(self, client: Any | None = None) -> None:
        self._client = client
        self._lock = threading.Lock()
        self._ensured_buckets: set[str] = set()

    def _get_client(self) -> Any:
        if self._client is not None:
            return self._client
        with self._lock:
            if self._client is None:
                try:
                    from minio import Minio
                except ImportError as exc:  # pragma: no cover
                    raise ApplicationError(
                        "后端缺少 minio 客户端依赖，请安装 minio>=7.2.0",
                        status_code=503,
                        code="OBJECT_STORAGE_UNAVAILABLE",
                    ) from exc
                self._client = Minio(
                    settings.minio.endpoint,
                    access_key=settings.minio.access_key,
                    secret_key=settings.minio.secret_key,
                    secure=settings.minio.secure,
                )
        return self._client

    def _ensure_bucket_sync(self, bucket: str) -> None:
        if bucket in self._ensured_buckets:
            return
        client = self._get_client()
        with self._lock:
            if bucket in self._ensured_buckets:
                return
            if not client.bucket_exists(bucket):
                try:
                    client.make_bucket(bucket)
                    logger.info("已自动创建 MinIO 业务桶", bucket=bucket)
                except Exception as exc:
                    if getattr(exc, "code", None) != "BucketAlreadyOwnedByYou":
                        raise
            self._ensured_buckets.add(bucket)

    def _put_file_sync(self, bucket: str, object_key: str, local_path: Path, content_type: str) -> str:
        self._ensure_bucket_sync(bucket)
        self._get_client().fput_object(bucket, object_key, str(local_path), content_type=content_type)
        return build_minio_uri(bucket, object_key)

    def _put_bytes_sync(self, bucket: str, object_key: str, data: bytes, content_type: str) -> str:
        self._ensure_bucket_sync(bucket)
        client = self._get_client()
        if hasattr(client, "put_object"):
            client.put_object(bucket, object_key, io.BytesIO(data), length=len(data), content_type=content_type)
            return build_minio_uri(bucket, object_key)
        with tempfile.TemporaryDirectory(prefix="minio_put_") as tmp_dir:
            tmp_file = Path(tmp_dir) / (Path(object_key).name or "object.bin")
            tmp_file.write_bytes(data)
            client.fput_object(bucket, object_key, str(tmp_file), content_type=content_type)
        return build_minio_uri(bucket, object_key)

    def _put_stream_sync(self, bucket: str, object_key: str, source: BinaryIO, content_type: str) -> str:
        self._ensure_bucket_sync(bucket)
        length = source.seek(0, io.SEEK_END)
        source.seek(0)
        self._get_client().put_object(
            bucket, object_key, source, length=length, content_type=content_type, num_parallel_uploads=1,
        )
        return build_minio_uri(bucket, object_key)

    async def put_stream(
        self, object_key: str, source: BinaryIO, *, content_type: str = "application/octet-stream", bucket: str | None = None,
    ) -> str:
        """上传调用方持有的可定位文件，由调用方负责关闭。"""
        target_bucket = bucket or settings.minio.knowledge_bucket
        try:
            return await to_thread.run_sync(self._put_stream_sync, target_bucket, object_key, source, content_type)
        except ApplicationError:
            raise
        except Exception as exc:
            logger.error("上传对象至 MinIO 失败", bucket=target_bucket, object_key=object_key, exc_info=True)
            raise ApplicationError(
                "对象存储暂不可用，文件上传失败，请稍后重试",
                status_code=503,
                code="OBJECT_STORAGE_UNAVAILABLE",
            ) from exc

    async def put_file(
        self,
        object_key: str,
        local_path: Path,
        *,
        content_type: str = "application/octet-stream",
        bucket: str | None = None,
    ) -> str:
        target_bucket = bucket or settings.minio.knowledge_bucket
        try:
            return await asyncio.to_thread(self._put_file_sync, target_bucket, object_key, local_path, content_type)
        except ApplicationError:
            raise
        except Exception as exc:  # noqa: BLE001
            logger.error("上传对象至 MinIO 失败", bucket=target_bucket, object_key=object_key, exc_info=True)
            raise ApplicationError(
                "对象存储暂不可用，文件上传失败，请稍后重试",
                status_code=503,
                code="OBJECT_STORAGE_UNAVAILABLE",
            ) from exc

    async def put_bytes(
        self,
        object_key: str,
        data: bytes,
        *,
        content_type: str = "application/octet-stream",
        bucket: str | None = None,
    ) -> str:
        target_bucket = bucket or settings.minio.knowledge_bucket
        try:
            return await asyncio.to_thread(self._put_bytes_sync, target_bucket, object_key, data, content_type)
        except ApplicationError:
            raise
        except Exception as exc:  # noqa: BLE001
            logger.error("上传字节对象至 MinIO 失败", bucket=target_bucket, object_key=object_key, exc_info=True)
            raise ApplicationError(
                "对象存储暂不可用，文件上传失败，请稍后重试",
                status_code=503,
                code="OBJECT_STORAGE_UNAVAILABLE",
            ) from exc

    def _exists_sync(self, storage_path: str) -> bool:
        if not is_minio_uri(storage_path):
            return Path(storage_path).is_file()
        bucket, key = parse_minio_uri(storage_path)
        try:
            self._get_client().stat_object(bucket, key)
            return True
        except Exception as exc:  # noqa: BLE001
            if getattr(exc, "code", None) in _NOT_FOUND_CODES:
                return False
            raise

    async def exists(self, storage_path: str) -> bool:
        try:
            return await asyncio.to_thread(self._exists_sync, storage_path)
        except ApplicationError:
            raise
        except Exception as exc:  # noqa: BLE001
            logger.error("检查 MinIO 对象存在性失败", storage_path=storage_path, exc_info=True)
            raise ApplicationError(
                "对象存储暂不可用，请稍后重试",
                status_code=503,
                code="OBJECT_STORAGE_UNAVAILABLE",
            ) from exc

    def _download_to_sync(self, storage_path: str, dest_path: Path) -> None:
        bucket, key = parse_minio_uri(storage_path)
        self._get_client().fget_object(bucket, key, str(dest_path))

    def _check_health_sync(self) -> None:
        client = self._get_client()
        client.list_buckets()

    async def check_health(self) -> None:
        """主动探测 MinIO 连通性与鉴权是否正常，供 /health/ready 就绪探针调用。"""
        await to_thread.run_sync(self._check_health_sync)

    @asynccontextmanager
    async def open_local_copy(
        self, storage_path: str, *, temp_dir: Path | None = None,
    ) -> AsyncGenerator[Path, None]:
        """按需提供可供本地读取的临时文件路径；MinIO 对象拉取到临时目录并在退出时自动清理。"""
        if not is_minio_uri(storage_path):
            local_path = Path(storage_path)
            if not await asyncio.to_thread(local_path.is_file):
                raise FileNotFoundError(storage_path)
            yield local_path
            return

        _, key = parse_minio_uri(storage_path)
        filename = Path(key).name or "object"
        tmp_root: str | None = None
        if temp_dir is not None:
            await to_thread.run_sync(lambda: temp_dir.mkdir(parents=True, exist_ok=True))
            tmp_root = str(temp_dir)
        with tempfile.TemporaryDirectory(prefix="minio_obj_", dir=tmp_root) as tmp_dir:
            dest_path = Path(tmp_dir) / filename
            try:
                await to_thread.run_sync(self._download_to_sync, storage_path, dest_path)
            except Exception as exc:  # noqa: BLE001
                if getattr(exc, "code", None) in _NOT_FOUND_CODES:
                    raise FileNotFoundError(storage_path) from exc
                logger.error("从 MinIO 拉取对象失败", storage_path=storage_path, exc_info=True)
                raise ApplicationError(
                    "对象存储暂不可用，读取文件失败，请稍后重试",
                    status_code=503,
                    code="OBJECT_STORAGE_UNAVAILABLE",
                ) from exc
            yield dest_path

    def _delete_object_sync(self, storage_path: str) -> None:
        if not is_minio_uri(storage_path):
            Path(storage_path).unlink(missing_ok=True)
            return
        bucket, key = parse_minio_uri(storage_path)
        try:
            self._get_client().remove_object(bucket, key)
        except Exception as exc:  # noqa: BLE001
            if getattr(exc, "code", None) in _NOT_FOUND_CODES:
                return
            raise

    async def delete_object(self, storage_path: str) -> None:
        try:
            await asyncio.to_thread(self._delete_object_sync, storage_path)
        except Exception:  # noqa: BLE001
            logger.warning("清理对象失败（已记录待后续巡检）", storage_path=storage_path, exc_info=True)

    def default_knowledge_bucket(self) -> str:
        return settings.minio.knowledge_bucket

    def put_text_sync(self, object_key: str, text: str, *, bucket: str | None = None) -> str:
        target_bucket = bucket or settings.minio.knowledge_bucket
        return self._put_bytes_sync(target_bucket, object_key, text.encode("utf-8"), "text/plain; charset=utf-8")

    def get_text_sync(self, object_key: str, *, bucket: str | None = None) -> str | None:
        target_bucket = bucket or settings.minio.knowledge_bucket
        client = self._get_client()
        response = None
        try:
            response = client.get_object(target_bucket, object_key)
            return response.read().decode("utf-8")
        except Exception as exc:  # noqa: BLE001
            if getattr(exc, "code", None) in _NOT_FOUND_CODES:
                return None
            raise
        finally:
            if response is not None:
                if hasattr(response, "close"):
                    response.close()
                if hasattr(response, "release_conn"):
                    response.release_conn()

    def list_keys_sync(self, prefix: str, *, bucket: str | None = None) -> list[str]:
        target_bucket = bucket or settings.minio.knowledge_bucket
        client = self._get_client()
        if not client.bucket_exists(target_bucket):
            return []
        keys: list[str] = []
        for obj in client.list_objects(target_bucket, prefix=prefix, recursive=True):
            object_name = getattr(obj, "object_name", None)
            if object_name:
                keys.append(str(object_name))
        return sorted(keys)

    def _delete_prefix_sync(self, bucket: str, prefix: str) -> None:
        client = self._get_client()
        if not client.bucket_exists(bucket):
            return
        for obj in client.list_objects(bucket, prefix=prefix, recursive=True):
            object_name = getattr(obj, "object_name", None)
            if object_name:
                client.remove_object(bucket, object_name)

    async def delete_prefix(self, prefix: str, *, bucket: str | None = None) -> None:
        target_bucket = bucket or settings.minio.knowledge_bucket
        try:
            await asyncio.to_thread(self._delete_prefix_sync, target_bucket, prefix)
        except Exception:  # noqa: BLE001
            logger.warning("按前缀清理 MinIO 对象失败", bucket=target_bucket, prefix=prefix, exc_info=True)


# 向后兼容别名：知识库等存量调用方仍可无缝使用 MinioDocumentStore / get_document_store
MinioDocumentStore = ObjectStorage
_object_storage = ObjectStorage()


def get_object_storage() -> ObjectStorage:
    return _object_storage


def get_document_store() -> ObjectStorage:
    return _object_storage
