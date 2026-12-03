"""为 MinerU 的 Markdown 整理标题层级。"""

import re
from pathlib import Path

from langchain_core.messages import HumanMessage, SystemMessage

from app.core.logging import get_logger
from app.infra.llm import get_role_model

from .parsers import MINERU_EXTENSIONS

logger = get_logger(__name__)
_MAX_NORMALIZE_CHARS = 8000
_HEADING = re.compile(r"^( {0,3})#{1,6}([ \t]+.*)$")
_FENCE = re.compile(r"^[ \t]*(?:(?:[-+*]|\d{1,9}[.)])[ \t]+)?(`{3,}|~{3,})(.*)$")
_RAW_HTML = re.compile(r"(?:^[ \t]*</?[A-Za-z][\w:-]*(?=[\s/>])|<!|<\?)", re.MULTILINE)
_LINE = re.compile(r"([^\r\n]*)(\r\n|\r|\n|$)")
_PROMPT = (
    "请整理以下 OCR Markdown 中已有标题的层级。只修改已有标题行开头的 # 数量。"
    "逐行保留原文、空行、正文和代码，直接返回整理后的 Markdown。"
)


def _markdown_lines(markdown: str) -> list[tuple[str, str]]:
    return [(match[1], match[2]) for match in _LINE.finditer(markdown) if match[0]]


def _apply_heading_levels(original: str, normalized: str) -> str | None:
    before, after = _markdown_lines(original), _markdown_lines(normalized)
    if len(before) != len(after):
        return None

    fence = ""
    for (source, _), (result, _) in zip(before, after, strict=True):
        marker = _FENCE.match(source)
        if marker:
            delimiter, rest = marker.groups()
            if not fence and (delimiter[0] == "~" or "`" not in rest):
                fence = delimiter
            elif fence and delimiter[0] == fence[0] and len(delimiter) >= len(fence) and not rest.strip():
                fence = ""
        if source == result:
            continue
        if fence or marker:
            return None
        source_heading = _HEADING.fullmatch(source)
        result_heading = _HEADING.fullmatch(result)
        if not source_heading or not result_heading or source_heading.groups() != result_heading.groups():
            return None
    return "".join(line + ending for (_, ending), (line, _) in zip(before, after, strict=True))


async def normalize_document_headings(file_path: Path, raw_markdown: str, user_id: int) -> str:
    if file_path.suffix.lower() not in MINERU_EXTENSIONS or len(raw_markdown) > _MAX_NORMALIZE_CHARS:
        return raw_markdown
    # MinerU 可能输出 HTML 表格或注释，保留这类文档的原始 Markdown。
    html = _RAW_HTML.search(raw_markdown.replace("\r\n", "\n").replace("\r", "\n"))
    if html or not any(_HEADING.fullmatch(line) for line, _ in _markdown_lines(raw_markdown)):
        return raw_markdown

    model = get_role_model("router", user_id=user_id, disable_streaming=True)
    response = await model.ainvoke([SystemMessage(content=_PROMPT), HumanMessage(content=raw_markdown)])
    normalized = response.content
    if isinstance(normalized, str):
        corrected = _apply_heading_levels(raw_markdown, normalized)
        if corrected is not None:
            return corrected
    logger.warning("标题整理输出超出标题层级变更范围，保留解析原文", file_name=file_path.name)
    return raw_markdown
