# 按文件类型生成 Markdown。富格式文件走 MinerU，超长 PDF 在后端分批解析后合并，再进入语义分块。

from __future__ import annotations

import asyncio
from pathlib import Path
from tempfile import TemporaryDirectory

from anyio import to_thread
from langchain_core.messages import HumanMessage, SystemMessage
from mineru import MinerU, PageLimitError
from pypdf import PdfReader, PdfWriter

from app.core.config import settings
from app.core.logging import get_logger
from app.infra.llm import get_role_model

from ..exceptions import (
    DocumentParseError,
    MinerUTokenMissingError,
    UnsupportedDocumentTypeError,
)
from .parse_checkpoint import ParseCheckpoint, ParsePaused

logger = get_logger(__name__)

TEXT_EXTENSIONS: frozenset[str] = frozenset({".md", ".markdown", ".txt"})
MINERU_EXTENSIONS: frozenset[str] = frozenset(
    {".pdf", ".doc", ".docx", ".ppt", ".pptx", ".png", ".jpg", ".jpeg"}
)

MARKDOWN_OPTIMIZATION_PROMPT = (
    "下面这份 Markdown 文档是从复杂版式文档（如 PDF 表格、多栏排版）经 OCR 提取得到的，可能存在标题层级错乱。\n"
    "请你在严格保持原文语义与条款数据一字不改的前提下，修正为格式规范的 Markdown：\n"
    "1. 标题等级从 `#` 一级标题起逐层递增（`#`、`##`、`###`、`####`），目录或封面标题不参与正文层级。\n"
    "2. 去除页眉页脚噪音与无意义空白，保留完整表格和列表内容。\n"
    "3. 直接输出整理后的 Markdown 正文，不要附加解释或 ```markdown 代码围栏。"
)


# 上传阶段校验可接受格式。确认或重试可以进一步要求解析服务已配置。
def validate_upload_supported(filename: str, *, require_parser: bool = True) -> str:
    """校验支持的格式，并按需检查 MinerU 配置。"""
    ext = Path(filename).suffix.lower()
    if ext in TEXT_EXTENSIONS:
        return ext.lstrip(".").upper()
    if ext in MINERU_EXTENSIONS:
        if require_parser and not settings.rag.mineru_token.strip():
            raise MinerUTokenMissingError()
        return ext.lstrip(".").upper()
    raise UnsupportedDocumentTypeError(f"暂不支持 '{ext or '未知'}' 格式文档")


MINERU_PAGE_LIMIT = 200
MINERU_FILE_LIMIT_BYTES = 200_000_000


class _MinerUPageLimitError(DocumentParseError):
    """精准解析接口拒绝当前批次的页数。"""


# 校验 MinerU 返回状态和正文。将页数限制识别为可继续细分的特定错误。
def _extract_markdown(client: MinerU, path: Path, *, timeout: int = 300) -> str:
    result = client.extract(str(path), ocr=True, timeout=timeout)
    if result.state != "done":
        reason = result.error or result.err_code or result.state
        if result.err_code == "-60006" or "number of pages exceeds limit" in reason.lower():
            raise _MinerUPageLimitError(f"MinerU 解析失败：{reason}")
        raise DocumentParseError(f"MinerU 解析失败：{reason}")
    if not result.markdown or not result.markdown.strip():
        raise DocumentParseError("MinerU 未能从文档中提取到有效文本内容")
    return result.markdown


# 使用实际页数、顶层书签和上游限制规划批次。出错时可缩小未完成区间，避免重新处理已有结果。
def _extract_long_pdf(
    reader: PdfReader, client: MinerU, page_limit: int, checkpoint: ParseCheckpoint | None = None,
) -> str:
    """优先在顶层书签处分批 OCR；所有批次成功后再统一按知识库策略切块。"""
    page_count = len(reader.pages)
    chapters: set[int] = set()
    try:
        # 损坏或缺失的书签不阻塞 OCR，页数上限仍可作为分批依据。
        raw_outline = reader.outline or []
    except Exception:  # noqa: BLE001
        raw_outline = []
    for item in raw_outline:
        # 嵌套列表代表次级书签。用顶层章节找批次边界，避免优先在章节内部分页。
        if isinstance(item, list):
            continue
        try:
            page_num = reader.get_destination_page_number(item)
            if isinstance(page_num, int) and 0 <= page_num < page_count:
                chapters.add(page_num)
        except Exception:  # noqa: BLE001
            continue
    sections: list[str] = []
    start = 0
    if checkpoint is not None:
        checkpoint.set_total_pages(page_count)
        # 先按原文顺序装入连续完成的批次。最后一批的结束位置就是下一批的起始位置。
        for _, start, path in checkpoint.batches():
            sections.append(path.read_text(encoding="utf-8"))
    with TemporaryDirectory(prefix="mineru-") as directory:
        while start < page_count:
            if checkpoint is not None:
                checkpoint.check_stop()
            end = min(start + page_limit, page_count)
            path = Path(directory) / "batch.pdf"
            try:
                while True:
                    if end < page_count:
                        # 在上限内找最靠后的章节起始页，把它留作下一批的首页。
                        end = max((p for p in chapters if p is not None and start < p <= end), default=end)
                    with PdfWriter() as writer:
                        # PDF 工具使用从 0 开始且不含结束页的区间。错误提示再换算成读者看到的页码。
                        writer.append(reader, pages=(start, end), import_outline=False)
                        writer.write(path)
                    if path.stat().st_size <= MINERU_FILE_LIMIT_BYTES:
                        try:
                            markdown = _extract_markdown(client, path, timeout=1800)
                            if checkpoint is not None:
                                # 把当前页区间及结果写到检查点。重启时可跳过这次 OCR。
                                checkpoint.save_batch(start, end, markdown)
                            sections.append(markdown)
                            break
                        except (PageLimitError, _MinerUPageLimitError):
                            if end == start + 1:
                                raise
                            # 服务端实测的限制可能比本地配置更小。缩短本批并沿用较小的后续批次上限。
                            page_limit = (end - start) // 2
                    elif end == start + 1:
                        raise DocumentParseError("单页 PDF 超过 MinerU 的 200 MB 文件大小限制")
                    # 保持起始页不变，缩短当前区间重试。前面完成的批次及其页码不受影响。
                    end = start + (end - start) // 2
            except Exception as exc:
                raise DocumentParseError(f"原文第 {start + 1}–{end} 页解析失败：{exc}") from exc
            path.unlink()
            start = end
    # 按原书页序合并 Markdown，再交给后续切块。OCR 批次与检索分块是两个阶段。
    return "\n\n".join(sections)


# 在同步线程中使用解析客户端。无论提取是否成功都释放客户端。
def _extract_with_mineru_sync(
    file_path: Path, token: str, checkpoint: ParseCheckpoint | None = None,
) -> str:
    """通过 mineru-open-sdk 同步执行富文档高精度解析并释放客户端资源"""
    client = MinerU(token)
    try:
        if file_path.suffix.lower() == ".pdf":
            with file_path.open("rb") as stream:
                reader = PdfReader(stream)
                pages = len(reader.pages)
                if checkpoint or pages > MINERU_PAGE_LIMIT or file_path.stat().st_size > MINERU_FILE_LIMIT_BYTES:
                    return _extract_long_pdf(reader, client, MINERU_PAGE_LIMIT, checkpoint)
                try:
                    return _extract_markdown(client, file_path)
                except (PageLimitError, _MinerUPageLimitError):
                    if pages <= 1:
                        raise
                    return _extract_long_pdf(reader, client, pages // 2)
        return _extract_markdown(client, file_path)
    finally:
        client.close()


# 结构整理只在适当大小的 OCR 结果上运行，输出用于下一步切块。
async def _optimize_markdown_headings(raw_markdown: str) -> str:
    """使用内部 router 职能模型规范化 MinerU 输出的 Markdown 标题层级"""
    model = get_role_model("router", disable_streaming=True)
    response = await model.ainvoke(
        [
            SystemMessage(content=MARKDOWN_OPTIMIZATION_PROMPT),
            HumanMessage(content=raw_markdown),
        ]
    )
    optimized = str(getattr(response, "content", "") or "").strip()
    return optimized or raw_markdown


# 统一解析入口，纯文本直接读取，富格式进入 OCR 分支。
async def parse_document_to_markdown(
    file_path: Path, *, checkpoint: ParseCheckpoint | None = None,
) -> str:
    """将上传文档解析为 Markdown 文本：纯文本直接按 UTF-8 读取，富格式文档唯一使用 MinerU"""
    ext = file_path.suffix.lower()

    if ext in TEXT_EXTENSIONS:
        try:
            content = (await asyncio.to_thread(file_path.read_text, encoding="utf-8-sig")).strip()
        except UnicodeDecodeError as exc:
            raise DocumentParseError("文本文件非 UTF-8 编码，无法解析") from exc
        if not content:
            raise DocumentParseError("文档内容为空")
        return content

    if ext in MINERU_EXTENSIONS:
        token = settings.rag.mineru_token.strip()
        if not token:
            raise MinerUTokenMissingError()
        try:
            raw_markdown = await to_thread.run_sync(_extract_with_mineru_sync, file_path, token, checkpoint)
            # 长文档直接保留 OCR 正文，避免整篇重写受模型输出长度限制而丢失章节。
            if len(raw_markdown) > 8000:
                return raw_markdown
            logger.info("MinerU 文档解析完成，开始标题层级规整", file_name=file_path.name)
            return await _optimize_markdown_headings(raw_markdown)
        except (DocumentParseError, ParsePaused):
            raise
        except Exception as exc:  # noqa: BLE001
            raise DocumentParseError(f"MinerU 文档解析失败: {exc}") from exc

    raise UnsupportedDocumentTypeError(f"暂不支持 '{ext or '未知'}' 格式文档")
