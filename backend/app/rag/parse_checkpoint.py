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

    def check_stop(self) -> None:
        if self.stop is not None and self.stop.is_set():
            raise ParsePaused()

    def _write(self, name: str, content: str) -> None:
        self.path.mkdir(parents=True, exist_ok=True)
        target = self.path / name
        staging = target.with_suffix(".tmp")
        staging.write_text(content, encoding="utf-8")
        staging.replace(target)

    def set_total_pages(self, total: int) -> None:
        self._write("pages.txt", str(total))
        if self.on_progress is not None:
            self.on_progress()

    def save_batch(self, start: int, end: int, markdown: str) -> None:
        self._write(f"{start:010d}-{end:010d}.md", markdown)
        if self.on_progress is not None:
            self.on_progress()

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

    def progress(self) -> tuple[int | None, int | None]:
        try:
            total = int((self.path / "pages.txt").read_text(encoding="utf-8").strip())
        except (FileNotFoundError, ValueError):
            return None, None
        batches = self.batches()
        return batches[-1][1] if batches else 0, total

    def load_markdown(self) -> str | None:
        try:
            return (self.path / "parsed.md").read_text(encoding="utf-8")
        except FileNotFoundError:
            return None

    def save_markdown(self, markdown: str) -> None:
        self._write("parsed.md", markdown)
