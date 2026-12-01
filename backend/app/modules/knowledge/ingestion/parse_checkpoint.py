# 在原文件旁记录 PDF 解析批次和合并结果。进度以连续完成的原页区间计算，支持重试和优雅停机。

from collections.abc import Callable
from pathlib import Path
import re
from threading import Event

_BATCH_STEM_RE = re.compile(r"^(\d+)-(\d+)$")


class ParsePaused(Exception):
    """后台任务在安全的批次边界暂停。"""


class ParseCheckpoint:
    """原始文件旁的解析产物，批次提交后可供后续进程复用。"""

    def __init__(
        self,
        source: Path,
        stop: Event | None = None,
        on_progress: Callable[[], None] | None = None,
    ) -> None:
        self.path = source.with_suffix(".ingest")
        self.stop = stop
        self.on_progress = on_progress

    # 在批次边界识别 Worker 的停机信号，允许上层把任务恢复到队列。
    def check_stop(self) -> None:
        if self.stop is not None and self.stop.is_set():
            raise ParsePaused()

    # 先写同目录临时文件，再替换正式结果，避免读取到不完整制品。
    def _write(self, name: str, content: str) -> None:
        self.path.mkdir(parents=True, exist_ok=True)
        target = self.path / name
        staging = target.with_suffix(".tmp")
        staging.write_text(content, encoding="utf-8")
        staging.replace(target)

    # 记录源文件总页数以支撑进度显示。
    def set_total_pages(self, total: int) -> None:
        self._write("pages.txt", str(total))
        if self.on_progress is not None:
            self.on_progress()

    # 以原始页区间为键保存批次结果。重试可以读取已完成的连续批次。
    def save_batch(self, start: int, end: int, markdown: str) -> None:
        self._write(f"{start:010d}-{end:010d}.md", markdown)
        if self.on_progress is not None:
            self.on_progress()

    # 按原文顺序认领连续批次，忽略异常名称或缺失区间后的结果。
    def batches(self) -> list[tuple[int, int, Path]]:
        if not self.path.exists():
            return []
        batches = []
        expected = 0
        for path in sorted(self.path.glob("*-*.md")):
            match = _BATCH_STEM_RE.match(path.stem)
            if match is None:
                continue
            start, end = int(match.group(1)), int(match.group(2))
            if start != expected or end <= start:
                break
            batches.append((start, end, path))
            expected = end
        return batches

    # 由已确认页区间和总页数重建前端进度。
    def progress(self) -> tuple[int | None, int | None]:
        try:
            total = int((self.path / "pages.txt").read_text(encoding="utf-8").strip())
        except (FileNotFoundError, ValueError):
            return None, None
        batches = self.batches()
        return batches[-1][1] if batches else 0, total

    # 在做分块或向量化重试时优先复用已合并正文。
    def load_markdown(self) -> str | None:
        try:
            return (self.path / "parsed.md").read_text(encoding="utf-8")
        except FileNotFoundError:
            return None

    # 原子保存全部批次合并后的文本。
    def save_markdown(self, markdown: str) -> None:
        self._write("parsed.md", markdown)
