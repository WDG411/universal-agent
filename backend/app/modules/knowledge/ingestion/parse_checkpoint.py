# 记录 PDF 解析批次和合并结果。生产环境（MinIO 文档）全程持久化至 MinIO `_checkpoints/{doc_id}/`，零本地落盘；
# 仅在显式传入本地 Path（历史存量文件或本地离线单测）时回退至本地目录。

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path
import re
import shutil
from threading import Event
from typing import Any
from uuid import UUID

from app.infra.object_storage import (
    ObjectStorage,
    get_document_store,
    is_minio_uri,
    make_checkpoint_prefix,
)

_BATCH_STEM_RE = re.compile(r"^(\d+)-(\d+)$")


class ParsePaused(Exception):
    """后台任务在安全的批次边界暂停。"""


class _LocalCheckpointBackend:
    """本地目录后端（仅用于历史本地路径兼容及本地单测）。"""

    def __init__(self, directory: Path) -> None:
        self.path = directory

    def write_text(self, name: str, content: str) -> None:
        self.path.mkdir(parents=True, exist_ok=True)
        target = self.path / name
        staging = target.with_suffix(".tmp")
        staging.write_text(content, encoding="utf-8")
        staging.replace(target)

    def read_text(self, name: str) -> str | None:
        try:
            return (self.path / name).read_text(encoding="utf-8")
        except FileNotFoundError:
            return None

    def list_batch_names(self) -> list[str]:
        if not self.path.exists():
            return []
        return sorted(p.name for p in self.path.glob("*-*.md") if p.is_file())

    def clear(self) -> None:
        if self.path.exists():
            shutil.rmtree(self.path, ignore_errors=True)


class _MinioCheckpointBackend:
    """MinIO 对象存储后端：将所有解析断点保存在 knowledge-documents 桶的 `_checkpoints/{doc_id}/` 前缀下。"""

    def __init__(self, prefix: str, storage: ObjectStorage) -> None:
        self.prefix = prefix if prefix.endswith("/") else f"{prefix}/"
        self._storage = storage

    def write_text(self, name: str, content: str) -> None:
        self._storage.put_text_sync(f"{self.prefix}{name}", content)

    def read_text(self, name: str) -> str | None:
        return self._storage.get_text_sync(f"{self.prefix}{name}")

    def list_batch_names(self) -> list[str]:
        keys = self._storage.list_keys_sync(self.prefix)
        names: list[str] = []
        for key in keys:
            if not key.startswith(self.prefix):
                continue
            name = key[len(self.prefix):]
            if "/" not in name and name.endswith(".md") and "-" in name:
                names.append(name)
        return sorted(names)

    def clear(self) -> None:
        self._storage._delete_prefix_sync(self._storage.default_knowledge_bucket(), self.prefix)


class ParseCheckpoint:
    """文档解析检查点：批次提交后可供后续进程复用，生产环境直存 MinIO 无本地持久化文件。"""

    def __init__(
        self,
        source: Path | str,
        stop: Event | None = None,
        on_progress: Callable[[], None] | None = None,
        *,
        minio_prefix: str | None = None,
        storage: ObjectStorage | None = None,
    ) -> None:
        self.stop = stop
        self.on_progress = on_progress
        self.minio_prefix = minio_prefix
        if minio_prefix is not None:
            self.path: Path | None = None
            self._backend: Any = _MinioCheckpointBackend(minio_prefix, storage or get_document_store())
        else:
            local_path = Path(source).with_suffix(".ingest")
            self.path = local_path
            self._backend = _LocalCheckpointBackend(local_path)

    @classmethod
    def for_document(
        cls,
        doc_id: UUID,
        storage_path: str,
        stop: Event | None = None,
        on_progress: Callable[[], None] | None = None,
        *,
        storage: ObjectStorage | None = None,
    ) -> ParseCheckpoint:
        """按文档存储位置构造检查点：MinIO 文档存 MinIO，历史本地路径回退本地目录。"""
        if is_minio_uri(storage_path):
            return cls(
                storage_path,
                stop=stop,
                on_progress=on_progress,
                minio_prefix=make_checkpoint_prefix(doc_id),
                storage=storage,
            )
        return cls(Path(storage_path), stop=stop, on_progress=on_progress)

    def check_stop(self) -> None:
        if self.stop is not None and self.stop.is_set():
            raise ParsePaused()

    def _write(self, name: str, content: str) -> None:
        self._backend.write_text(name, content)

    def set_total_pages(self, total: int) -> None:
        self._write("pages.txt", str(total))
        if self.on_progress is not None:
            self.on_progress()

    def save_batch(self, start: int, end: int, markdown: str) -> None:
        self._write(f"{start:010d}-{end:010d}.md", markdown)
        if self.on_progress is not None:
            self.on_progress()

    def _contiguous_batch_names(self) -> list[tuple[int, int, str]]:
        batches: list[tuple[int, int, str]] = []
        expected = 0
        for name in self._backend.list_batch_names():
            stem = name[:-3] if name.endswith(".md") else name
            match = _BATCH_STEM_RE.match(stem)
            if match is None:
                continue
            start, end = int(match.group(1)), int(match.group(2))
            if start != expected or end <= start:
                break
            batches.append((start, end, name))
            expected = end
        return batches

    def batches(self) -> list[tuple[int, int, Path]]:
        """兼容本地路径检查点测试的批次列表（仅本地模式返回 Path）。"""
        if self.path is None:
            return [(start, end, Path(name)) for start, end, name in self._contiguous_batch_names()]
        return [(start, end, self.path / name) for start, end, name in self._contiguous_batch_names()]

    def batch_texts(self) -> list[tuple[int, int, str]]:
        """按原文顺序读取连续已完成批次的 Markdown 文本（兼容 MinIO 与本地后端）。"""
        result: list[tuple[int, int, str]] = []
        for start, end, name in self._contiguous_batch_names():
            text = self._backend.read_text(name)
            if text is None:
                break
            result.append((start, end, text))
        return result

    def progress(self) -> tuple[int | None, int | None]:
        raw_total = self._backend.read_text("pages.txt")
        if raw_total is None:
            return None, None
        try:
            total = int(raw_total.strip())
        except ValueError:
            return None, None
        batches = self._contiguous_batch_names()
        return batches[-1][1] if batches else 0, total

    def load_markdown(self) -> str | None:
        return self._backend.read_text("parsed.md")

    def save_markdown(self, markdown: str) -> None:
        self._write("parsed.md", markdown)

    def load_raw_markdown(self) -> str | None:
        return self._backend.read_text("raw.md")

    def save_raw_markdown(self, markdown: str) -> None:
        self._write("raw.md", markdown)

    def clear(self) -> None:
        self._backend.clear()
