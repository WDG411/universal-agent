# 按文件类型生成 Markdown。富格式文件走 MinerU，超长 PDF 在后端分批解析后合并，再进入语义分块。

from __future__ import annotations  # 引入 annotations，供下文使用。

import asyncio  # 使用 Python 异步任务与事件循环。
from pathlib import Path  # 以结构化路径访问本地存储。
from tempfile import TemporaryDirectory  # 引入 TemporaryDirectory，供下文使用。

from anyio import to_thread  # 引入 to_thread，供下文使用。
from langchain_core.messages import HumanMessage, SystemMessage  # 识别或构造用户消息，并向模型传入系统行为约束。
from mineru import MinerU, PageLimitError  # 引入供本文件共用的 MinerU、PageLimitError。
from pypdf import PdfReader, PdfWriter  # 引入供本文件共用的 PdfReader、PdfWriter。

from app.core.config import settings  # 引入 settings，供下文使用。
from app.core.logging import get_logger  # 获取结构化日志器。
from app.infra.llm import get_role_model  # 解析职责绑定的对话模型。

from ..exceptions import (  # 从 ..exceptions 引入下面这组依赖。
    DocumentParseError,  # 补全当前多行表达式的组成项。
    MinerUTokenMissingError,  # 补全当前多行表达式的组成项。
    UnsupportedDocumentTypeError,  # 补全当前多行表达式的组成项。
)  # 结束本组导入项。
from .parse_checkpoint import ParseCheckpoint, ParsePaused  # 引入供本文件共用的 ParseCheckpoint、ParsePaused。

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。

TEXT_EXTENSIONS: frozenset[str] = frozenset({".md", ".markdown", ".txt"})  # 为TEXT_EXTENSIONS调用 frozenset 处理当前值。
MINERU_EXTENSIONS: frozenset[str] = frozenset(  # 为MINERU_EXTENSIONS调用 frozenset 处理当前值。
    {".pdf", ".doc", ".docx", ".ppt", ".pptx", ".png", ".jpg", ".jpeg"}  # 附加这行文字到当前模板或固定值。
)  # 结束 frozenset 的参数列表。

MARKDOWN_OPTIMIZATION_PROMPT = (  # 保存 MARKDOWN_OPTIMIZATION_PROMPT 使用的原始文本模板。
    "下面这份 Markdown 文档是从复杂版式文档（如 PDF 表格、多栏排版）经 OCR 提取得到的，可能存在标题层级错乱。\n"  # 附加这行文字到当前模板或固定值。
    "请你在严格保持原文语义与条款数据一字不改的前提下，修正为格式规范的 Markdown：\n"  # 附加这行文字到当前模板或固定值。
    "1. 标题等级从 `#` 一级标题起逐层递增（`#`、`##`、`###`、`####`），目录或封面标题不参与正文层级。\n"  # 附加这行文字到当前模板或固定值。
    "2. 去除页眉页脚噪音与无意义空白，保留完整表格和列表内容。\n"  # 附加这行文字到当前模板或固定值。
    "3. 直接输出整理后的 Markdown 正文，不要附加解释或 ```markdown 代码围栏。"  # 附加这行文字到当前模板或固定值。
)  # 结束当前多行表达式。


# 上传阶段校验可接受格式。确认或重试可以进一步要求解析服务已配置。
def validate_upload_supported(filename: str, *, require_parser: bool = True) -> str:  # 上传阶段校验可接受格式。确认或重试可以进一步要求解析服务已配置。
    """校验支持的格式，并按需检查 MinerU 配置。"""
    ext = Path(filename).suffix.lower()  # lower 的结果，结果存入ext。
    if ext in TEXT_EXTENSIONS:  # 仅当条件成立时执行：ext属于TEXT_EXTENSIONS。
        return ext.lstrip(".").upper()  # 返回upper 的结果。
    if ext in MINERU_EXTENSIONS:  # 仅当条件成立时执行：ext属于MINERU_EXTENSIONS。
        if require_parser and not settings.rag.mineru_token.strip():  # 仅当条件成立时执行：require_parser且未满足清理边缘的字符。
            raise MinerUTokenMissingError()  # 抛出创建 MinerUTokenMissingError 实例，交由上层处理。
        return ext.lstrip(".").upper()  # 返回upper 的结果。
    raise UnsupportedDocumentTypeError(f"暂不支持 '{ext or '未知'}' 格式文档")  # 抛出创建 UnsupportedDocumentTypeError 实例，交由上层处理。


MINERU_PAGE_LIMIT = 200  # 设置MINERU_PAGE_LIMIT。
MINERU_FILE_LIMIT_BYTES = 200_000_000  # 设置MINERU_FILE_LIMIT_BYTES。


class _MinerUPageLimitError(DocumentParseError):  # 定义 _MinerUPageLimitError 的数据结构与行为。
    """精准解析接口拒绝当前批次的页数。"""


# 校验 MinerU 返回状态和正文。将页数限制识别为可继续细分的特定错误。
def _extract_markdown(client: MinerU, path: Path, *, timeout: int = 300) -> str:  # 校验 MinerU 返回状态和正文。将页数限制识别为可继续细分的特定错误。
    result = client.extract(str(path), ocr=True, timeout=timeout)  # extract 的结果，结果存入result。
    if result.state != "done":  # 仅当条件成立时执行：图状态不同于「done」。
        reason = result.error or result.err_code or result.state  # 设置reason。
        # 仅当条件成立时执行：result的 err_code等于「-60006」或「number of pages exceeds …」属于lower 的结果。
        if result.err_code == "-60006" or "number of pages exceeds limit" in reason.lower():
            raise _MinerUPageLimitError(f"MinerU 解析失败：{reason}")  # 抛出_MinerUPageLimitError 的结果，交由上层处理。
        raise DocumentParseError(f"MinerU 解析失败：{reason}")  # 抛出创建 DocumentParseError 实例，交由上层处理。
    if not result.markdown or not result.markdown.strip():  # 仅当条件成立时执行：未满足result的 markdown或未满足清理边缘的字符。
        raise DocumentParseError("MinerU 未能从文档中提取到有效文本内容")  # 抛出创建 DocumentParseError 实例，交由上层处理。
    return result.markdown  # 返回result的 markdown。


# 使用实际页数、顶层书签和上游限制规划批次。出错时可缩小未完成区间，避免重新处理已有结果。
def _extract_long_pdf(  # 使用实际页数、顶层书签和上游限制规划批次。出错时可缩小未完成区间，避免重新处理已有结果。
    reader: PdfReader, client: MinerU, page_limit: int, checkpoint: ParseCheckpoint | None = None,  # 接收参数 client，类型由签名约束。
) -> str:  # 使用str作为当前表达式的输入。
    """优先在顶层书签处分批 OCR；所有批次成功后再统一按知识库策略切块。"""
    page_count = len(reader.pages)  # 统计元素数量，结果存入page_count。
    chapters: set[int] = set()  # 为chapters设置标志或创建去重集合。
    try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
        # 损坏或缺失的书签不阻塞 OCR，页数上限仍可作为分批依据。
        raw_outline = reader.outline or []  # 设置raw_outline。
    except Exception:  # noqa: BLE001
        raw_outline = []  # 设置raw_outline。
    for item in raw_outline:  # 逐项处理raw_outline中的 item。
        # 嵌套列表代表次级书签。用顶层章节找批次边界，避免优先在章节内部分页。
        if isinstance(item, list):  # 仅当条件成立时执行：isinstance 的结果。
            continue  # 结束当前项的处理并检查下一项。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            page_num = reader.get_destination_page_number(item)  # 读取 destination_page_number，结果存入page_num。
            if isinstance(page_num, int) and 0 <= page_num < page_count:  # 仅当条件成立时执行：isinstance 的结果且0最多为page_num且小于page_count。
                chapters.add(page_num)  # 把当前对象纳入会话或集合。
        except Exception:  # noqa: BLE001
            continue  # 结束当前项的处理并检查下一项。
    sections: list[str] = []  # 设置sections并声明其类型。
    start = 0  # 设置start。
    if checkpoint is not None:  # 仅当条件成立时执行：checkpoint不指向空值。
        checkpoint.set_total_pages(page_count)  # 调用 set_total_pages 处理当前值。
        # 先按原文顺序装入连续完成的批次。最后一批的结束位置就是下一批的起始位置。
        for _, start, path in checkpoint.batches():  # 逐项处理batches 的结果中的 有序元组。
            sections.append(path.read_text(encoding="utf-8"))  # 把当前项追加到末尾。
    with TemporaryDirectory(prefix="mineru-") as directory:  # 在受控上下文中创建 TemporaryDirectory 实例，退出时自动清理。
        while start < page_count:  # 继续迭代，直到条件变化：start小于page_count。
            if checkpoint is not None:  # 仅当条件成立时执行：checkpoint不指向空值。
                checkpoint.check_stop()  # 执行 check_stop 步骤。
            end = min(start + page_limit, page_count)  # min 的结果，结果存入end。
            path = Path(directory) / "batch.pdf"  # 设置path。
            try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
                while True:  # 继续迭代，直到条件变化：真。
                    if end < page_count:  # 仅当条件成立时执行：end小于page_count。
                        # 在上限内找最靠后的章节起始页，把它留作下一批的首页。
                        end = max((p for p in chapters if p is not None and start < p <= end), default=end)  # max 的结果，结果存入end。
                    with PdfWriter() as writer:  # 在受控上下文中创建 PdfWriter 实例，退出时自动清理。
                        # PDF 工具使用从 0 开始且不含结束页的区间。错误提示再换算成读者看到的页码。
                        writer.append(reader, pages=(start, end), import_outline=False)  # 把当前项追加到末尾。
                        writer.write(path)  # 调用 write 处理当前值。
                    if path.stat().st_size <= MINERU_FILE_LIMIT_BYTES:  # 仅当条件成立时执行：stat 的结果的 st_size最多为MINERU_FILE_LIMIT_BYTES。
                        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
                            markdown = _extract_markdown(client, path, timeout=1800)  # _extract_markdown 的结果，结果存入markdown。
                            if checkpoint is not None:  # 仅当条件成立时执行：checkpoint不指向空值。
                                # 把当前页区间及结果写到检查点。重启时可跳过这次 OCR。
                                checkpoint.save_batch(start, end, markdown)  # 调用 save_batch 处理当前值。
                            sections.append(markdown)  # 把当前项追加到末尾。
                            break  # 已取得所需结果，结束当前循环。
                        except (PageLimitError, _MinerUPageLimitError):  # 捕获有序元组并进入恢复或响应处理。
                            if end == start + 1:  # 仅当条件成立时执行：end等于按运算规则计算的值。
                                raise  # 保留原异常与调用栈继续向外传播。
                            # 服务端实测的限制可能比本地配置更小。缩短本批并沿用较小的后续批次上限。
                            page_limit = (end - start) // 2  # 设置page_limit。
                    elif end == start + 1:  # 仅当条件成立时执行：end等于按运算规则计算的值。
                        raise DocumentParseError("单页 PDF 超过 MinerU 的 200 MB 文件大小限制")  # 抛出创建 DocumentParseError 实例，交由上层处理。
                    # 保持起始页不变，缩短当前区间重试。前面完成的批次及其页码不受影响。
                    end = start + (end - start) // 2  # 设置end。
            except Exception as exc:  # 捕获Exception并进入恢复或响应处理。
                raise DocumentParseError(f"原文第 {start + 1}–{end} 页解析失败：{exc}") from exc  # 抛出创建 DocumentParseError 实例，交由上层处理。
            path.unlink()  # 删除指定文件。
            start = end  # 设置start。
    # 按原书页序合并 Markdown，再交给后续切块。OCR 批次与检索分块是两个阶段。
    return "\n\n".join(sections)  # 返回用指定分隔符拼接内容。


# 在同步线程中使用解析客户端。无论提取是否成功都释放客户端。
def _extract_with_mineru_sync(  # 在同步线程中使用解析客户端。无论提取是否成功都释放客户端。
    file_path: Path, token: str, checkpoint: ParseCheckpoint | None = None,  # 接收参数 token，类型由签名约束。
) -> str:  # 使用str作为当前表达式的输入。
    """通过 mineru-open-sdk 同步执行富文档高精度解析并释放客户端资源"""
    client = MinerU(token)  # 创建 MinerU 实例，结果存入client。
    try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
        if file_path.suffix.lower() == ".pdf":  # 仅当条件成立时执行：lower 的结果等于「.pdf」。
            with file_path.open("rb") as stream:  # 在受控上下文中open 的结果，退出时自动清理。
                reader = PdfReader(stream)  # 创建 PdfReader 实例，结果存入reader。
                pages = len(reader.pages)  # 统计元素数量，结果存入pages。
                # 仅当条件成立时执行：checkpoint或pages大于MINERU_PAGE_LIMIT或stat 的结果的 st_size大于MINERU_FILE_LIMI…。
                if checkpoint or pages > MINERU_PAGE_LIMIT or file_path.stat().st_size > MINERU_FILE_LIMIT_BYTES:
                    return _extract_long_pdf(reader, client, MINERU_PAGE_LIMIT, checkpoint)  # 返回_extract_long_pdf 的结果。
                try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
                    return _extract_markdown(client, file_path)  # 返回_extract_markdown 的结果。
                except (PageLimitError, _MinerUPageLimitError):  # 捕获有序元组并进入恢复或响应处理。
                    if pages <= 1:  # 仅当条件成立时执行：pages最多为1。
                        raise  # 保留原异常与调用栈继续向外传播。
                    return _extract_long_pdf(reader, client, pages // 2)  # 返回_extract_long_pdf 的结果。
        return _extract_markdown(client, file_path)  # 返回_extract_markdown 的结果。
    finally:  # 无论任务成功、异常或取消，都执行资源收尾。
        client.close()  # 执行 close 步骤。


# 结构整理只在适当大小的 OCR 结果上运行，输出用于下一步切块。
async def _optimize_markdown_headings(raw_markdown: str) -> str:  # 结构整理只在适当大小的 OCR 结果上运行，输出用于下一步切块。
    """使用内部 router 职能模型规范化 MinerU 输出的 Markdown 标题层级"""
    model = get_role_model("router", disable_streaming=True)  # 解析职责绑定的对话模型，结果存入模型客户端。
    response = await model.ainvoke(  # 等待异步运行组件并等待结构化结果，结果存入HTTP 响应。
        [  # 补充当前集合的这一项。
            SystemMessage(content=MARKDOWN_OPTIMIZATION_PROMPT),  # 提供正文内容。
            HumanMessage(content=raw_markdown),  # 提供正文内容。
        ]  # 结束当前集合。
    )  # 结束 model.ainvoke 的参数列表。
    optimized = str(getattr(response, "content", "") or "").strip()  # 清理边缘的字符，结果存入optimized。
    return optimized or raw_markdown  # 返回optimized或raw_markdown。


# 统一解析入口，纯文本直接读取，富格式进入 OCR 分支。
async def parse_document_to_markdown(  # 统一解析入口，纯文本直接读取，富格式进入 OCR 分支。
    file_path: Path, *, checkpoint: ParseCheckpoint | None = None,  # 接收参数 file_path，类型由签名约束。
) -> str:  # 使用str作为当前表达式的输入。
    """将上传文档解析为 Markdown 文本：纯文本直接按 UTF-8 读取，富格式文档唯一使用 MinerU"""
    ext = file_path.suffix.lower()  # lower 的结果，结果存入ext。

    if ext in TEXT_EXTENSIONS:  # 仅当条件成立时执行：ext属于TEXT_EXTENSIONS。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            content = (await asyncio.to_thread(file_path.read_text, encoding="utf-8-sig")).strip()  # 清理边缘的字符，结果存入正文内容。
        except UnicodeDecodeError as exc:  # 捕获UnicodeDecodeError并进入恢复或响应处理。
            raise DocumentParseError("文本文件非 UTF-8 编码，无法解析") from exc  # 抛出创建 DocumentParseError 实例，交由上层处理。
        if not content:  # 仅当条件成立时执行：未满足正文内容。
            raise DocumentParseError("文档内容为空")  # 抛出创建 DocumentParseError 实例，交由上层处理。
        return content  # 返回正文内容。

    if ext in MINERU_EXTENSIONS:  # 仅当条件成立时执行：ext属于MINERU_EXTENSIONS。
        token = settings.rag.mineru_token.strip()  # 清理边缘的字符，结果存入token。
        if not token:  # 仅当条件成立时执行：未满足token。
            raise MinerUTokenMissingError()  # 抛出创建 MinerUTokenMissingError 实例，交由上层处理。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            raw_markdown = await to_thread.run_sync(_extract_with_mineru_sync, file_path, token, checkpoint)  # 等待run_sync 的结果，结果存入raw_markdown。
            # 长文档直接保留 OCR 正文，避免整篇重写受模型输出长度限制而丢失章节。
            if len(raw_markdown) > 8000:  # 仅当条件成立时执行：统计元素数量大于8000。
                return raw_markdown  # 返回raw_markdown。
            logger.info("MinerU 文档解析完成，开始标题层级规整", file_name=file_path.name)  # 记录关键运行进展。
            return await _optimize_markdown_headings(raw_markdown)  # 返回等待_optimize_markdown_headings 的结果。
        except (DocumentParseError, ParsePaused):  # 捕获有序元组并进入恢复或响应处理。
            raise  # 保留原异常与调用栈继续向外传播。
        except Exception as exc:  # noqa: BLE001
            raise DocumentParseError(f"MinerU 文档解析失败: {exc}") from exc  # 抛出创建 DocumentParseError 实例，交由上层处理。

    raise UnsupportedDocumentTypeError(f"暂不支持 '{ext or '未知'}' 格式文档")  # 抛出创建 UnsupportedDocumentTypeError 实例，交由上层处理。
