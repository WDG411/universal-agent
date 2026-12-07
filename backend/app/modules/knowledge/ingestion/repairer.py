"""文档解析后 LLM 修复与结构优化层：面向 MinerU 及全部解析器产出，按段安全修复并支持独立模型职责与提示词覆盖。"""

from __future__ import annotations

from pathlib import Path
import re
import time
from typing import TYPE_CHECKING

from langchain_core.language_models import BaseChatModel
from langchain_core.messages import HumanMessage, SystemMessage

from app.common.prompts import DEFAULT_DOCUMENT_REPAIR_PROMPT
from app.core.logging import get_logger
from app.infra.database import open_session
from app.infra.llm import ModelNotFoundError, get_role_model
from app.infra.system_settings import get_system_prompt_overrides

if TYPE_CHECKING:
    from .parse_checkpoint import ParseCheckpoint

logger = get_logger(__name__)

# 单段上限控制在 5000 字符以内，兼顾上下文完整度、模型输出长度上限与失败粒度隔离。
_DEFAULT_SEGMENT_MAX_CHARS = 5000
_MIN_LENGTH_CHECK_CHARS = 120
_MIN_EXPANSION_CHECK_CHARS = 200
_MIN_RETAIN_RATIO = 0.45
_MAX_EXPAND_RATIO = 1.85

_FENCE_RE = re.compile(r"^[ \t]*(`{3,}|~{3,})(.*)$")
_OUTER_FENCE_RE = re.compile(r"^```(?:markdown|md)?[ \t]*\n([\s\S]*?)\n```[ \t]*$", re.IGNORECASE)


def split_repair_segments(markdown: str, *, max_chars: int = _DEFAULT_SEGMENT_MAX_CHARS) -> list[str]:
    """按空行与标题边界切分长文档，同时保证代码围栏完整不被拦腰截断。"""
    normalized = markdown.replace("\r\n", "\n").replace("\r", "\n")
    if len(normalized) <= max_chars:
        return [normalized]

    # 先按不可拆分原子块（普通段落 / 完整代码块）聚合。
    blocks: list[str] = []
    current_lines: list[str] = []
    fence_char = ""
    fence_len = 0

    def _flush() -> None:
        if current_lines:
            blocks.append("\n".join(current_lines))
            current_lines.clear()

    for line in normalized.split("\n"):
        fence_match = _FENCE_RE.match(line)
        if fence_match:
            marker = fence_match.group(1)
            if not fence_char:
                fence_char = marker[0]
                fence_len = len(marker)
            elif marker[0] == fence_char and len(marker) >= fence_len and not fence_match.group(2).strip():
                fence_char = ""
                fence_len = 0
            current_lines.append(line)
            continue

        if not fence_char and line.strip() == "":
            _flush()
            continue

        # 遇到新 Markdown 标题且当前块非空时优先切块，便于按章节语义修复。
        if not fence_char and line.lstrip().startswith("#") and current_lines:
            _flush()
        current_lines.append(line)

    _flush()

    segments: list[str] = []
    buf: list[str] = []
    buf_len = 0

    for block in blocks:
        block_len = len(block)
        sep_len = 2 if buf else 0
        if buf and buf_len + sep_len + block_len > max_chars:
            segments.append("\n\n".join(buf))
            buf = [block]
            buf_len = block_len
        else:
            buf.append(block)
            buf_len += sep_len + block_len

    if buf:
        segments.append("\n\n".join(buf))

    return segments or [normalized]


def _strip_outer_markdown_fence(text: str) -> str:
    stripped = text.strip()
    match = _OUTER_FENCE_RE.match(stripped)
    return match.group(1).strip() if match else stripped


def _extract_response_text(content: object) -> str:
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        parts: list[str] = []
        for item in content:
            if isinstance(item, str):
                parts.append(item)
            elif isinstance(item, dict) and isinstance(item.get("text"), str):
                parts.append(item["text"])
        return "".join(parts)
    return ""


def _is_safe_repair(original: str, repaired: str) -> bool:
    """防止模型输出空内容、严重截断原文或过度幻觉扩写。"""
    orig_len = len(original.strip())
    rep_len = len(repaired.strip())
    if rep_len == 0:
        return False
    if orig_len >= _MIN_LENGTH_CHECK_CHARS and rep_len < orig_len * _MIN_RETAIN_RATIO:
        return False
    if orig_len >= _MIN_EXPANSION_CHECK_CHARS and rep_len > orig_len * _MAX_EXPAND_RATIO:
        return False
    return True


def _resolve_repair_model(user_id: int) -> tuple[BaseChatModel | None, str | None]:
    """优先使用独立的 `document_repair` 职责模型，未绑定时平滑回退 `router`。"""
    for role in ("document_repair", "router"):
        try:
            return get_role_model(role, user_id=user_id, disable_streaming=True), role
        except ModelNotFoundError:
            continue
    return None, None


async def _load_repair_system_prompt() -> str:
    """读取控制台系统提示词覆盖，异常或未配置时回退内置默认提示词。"""
    try:
        async with open_session() as session:
            overrides = await get_system_prompt_overrides(session)
        custom = overrides.get("document_repair", "").strip()
        if custom:
            return custom
    except Exception:
        logger.warning("读取文档解析修复提示词覆盖失败，沿用默认提示词", exc_info=True)
    return DEFAULT_DOCUMENT_REPAIR_PROMPT


async def repair_parsed_markdown(
    file_path: Path,
    raw_markdown: str,
    user_id: int,
    *,
    checkpoint: ParseCheckpoint | None = None,
) -> str:
    """对任意解析器产出的 Markdown/纯文本执行分段 LLM 修复与结构优化。"""
    if not raw_markdown.strip():
        return raw_markdown

    model, resolved_role = _resolve_repair_model(user_id)
    if model is None:
        logger.info(
            "未配置文档解析修复模型，跳过 LLM 修复并保留解析原文",
            file_name=file_path.name,
            user_id=user_id,
        )
        return raw_markdown

    started_at = time.perf_counter()
    system_prompt = await _load_repair_system_prompt()
    segments = split_repair_segments(raw_markdown)
    total_segments = len(segments)
    repaired_parts: list[str] = []
    repaired_count = 0
    fallback_count = 0

    for index, segment in enumerate(segments, start=1):
        if checkpoint is not None:
            checkpoint.check_stop()

        user_prompt = (
            f"文件名：{file_path.name}（第 {index}/{total_segments} 段）\n\n"
            f"以下是解析器产出的原始内容，请直接输出修复后的 Markdown：\n\n{segment}"
        )
        try:
            response = await model.ainvoke([
                SystemMessage(content=system_prompt),
                HumanMessage(content=user_prompt),
            ])
            candidate = _strip_outer_markdown_fence(_extract_response_text(response.content))
            if _is_safe_repair(segment, candidate):
                repaired_parts.append(candidate)
                repaired_count += 1
            else:
                fallback_count += 1
                logger.warning(
                    "文档片段修复触发安全护栏，保留该段原文",
                    file_name=file_path.name,
                    segment=f"{index}/{total_segments}",
                    original_len=len(segment),
                    repaired_len=len(candidate),
                )
                repaired_parts.append(segment)
        except Exception:
            fallback_count += 1
            logger.warning(
                "文档片段 LLM 修复调用失败，保留该段原文",
                file_name=file_path.name,
                segment=f"{index}/{total_segments}",
                exc_info=True,
            )
            repaired_parts.append(segment)

    result = "\n\n".join(repaired_parts)
    logger.info(
        "文档解析 LLM 修复优化完成",
        file_name=file_path.name,
        user_id=user_id,
        role=resolved_role,
        segments=total_segments,
        repaired_segments=repaired_count,
        fallback_segments=fallback_count,
        duration_ms=round((time.perf_counter() - started_at) * 1000, 1),
    )
    return result
