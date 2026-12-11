# 覆盖分阶段上传、PDF 检查点、模型建议、Milvus 父子检索与来源传递。部分用例使用真实 PostgreSQL 和向量服务。

import asyncio  # 使用 Python 异步任务与事件循环。
import json  # 编解码 JSON 协议与持久化数据。
import sys  # 读取操作系统标识及模块运行环境。
import time  # 读取计时器或系统时钟。
from unittest.mock import ANY, AsyncMock, MagicMock, Mock, patch
import uuid  # 引入 uuid，供下文使用。
from threading import Event  # 引入 Event，供下文使用。
from types import SimpleNamespace  # 引入 SimpleNamespace，供下文使用。

from psycopg import connect  # 引入 connect，供下文使用。
from pypdf import PdfReader, PdfWriter  # 引入供本文件共用的 PdfReader、PdfWriter。
from fastapi.testclient import TestClient  # 引入 TestClient，供下文使用。
from langchain_core.language_models.fake_chat_models import FakeMessagesListChatModel  # 引入 FakeMessagesListChatModel，供下文使用。
from langchain_core.messages import AIMessage  # 识别或构造模型消息。
import pytest  # 声明测试用例、断言辅助和 fixtures。

from app.modules.runs.engine.execution import RunExecution  # 包装主图执行和流式翻译能力。
from app.modules.runs.engine.graphs.orchestrator import build_main_graph
from app.modules.runs.engine.schemas import ReviewDecision, RouteDecision  # 引入供本文件共用的 ReviewDecision、RouteDecision。
from app.modules.runs.engine.strategies import WorkflowStrategies
from app.core.config import settings  # 引入 settings，供下文使用。
from app.infra.llm import (  # 从 app.infra.llm 引入下面这组依赖。
    get_embedding_model,  # 补全当前多行表达式的组成项。
    get_reranker,  # 补全当前多行表达式的组成项。
    get_role_embedding,  # 补全当前多行表达式的组成项。
    get_role_reranker,  # 补全当前多行表达式的组成项。
)  # 结束本组导入项。
from app.main import app  # 引入 app，供下文使用。
from app.infra.database import close_database, open_session  # 释放业务数据库连接池，并打开独立的短生命周期会话。
from app.modules.auth.sessions import AccessIdentity  # 直接构造测试所需的登录会话身份。
from app.modules.auth.streams import SessionRevocations  # 提供测试流的撤销订阅器。
from app.modules.knowledge.notifications import KnowledgeNotifications, notify_ingestion_change  # 建立知识库变更通知协调器。
from app.modules.knowledge.router import knowledge_events  # 引入 knowledge_events，供下文使用。
from app.modules.knowledge.ingestion.adapters import open_vector_index
from app.modules.knowledge.ingestion.splitter import ParentChildSplitter  # 引入 ParentChildSplitter，供下文使用。
from app.modules.knowledge.ingestion.strategies import IngestionStrategies
from app.modules.knowledge.ingestion.titles import normalize_document_headings
from app.modules.knowledge.ingestion.worker import _process_next  # 服务测试主动领取后台任务。
from app.modules.models.service import refresh_model_catalog  # 向测试消费者提供目录刷新。
from app.modules.knowledge.ingestion.chunking import ChunkingConfig, ChunkingRecommendation  # 引入供本文件共用的 ChunkingConfig、ChunkingRecommendation。
from app.modules.knowledge.exceptions import DocumentParseError  # 引入 DocumentParseError，供下文使用。
from app.modules.knowledge.ingestion.parsers import parse_document_to_markdown  # 引入 parse_document_to_markdown，供下文使用。
from app.modules.knowledge.retrieval.query_expansion import QueryExpansion  # 引入 QueryExpansion，供下文使用。
from app.modules.knowledge.ingestion.parse_checkpoint import ParseCheckpoint, ParsePaused  # 引入供本文件共用的 ParseCheckpoint、ParsePaused。


if sys.platform == "win32":  # 仅当条件成立时执行：sys的 platform等于「win32」。
    asyncio.set_event_loop_policy(asyncio.WindowsSelectorEventLoopPolicy())  # 调用 set_event_loop_policy 处理当前值。


class _ToolFakeLLM(FakeMessagesListChatModel):  # 定义 _ToolFakeLLM 的数据结构与行为。
    def bind_tools(self, tools, **kwargs):  # 向模型声明可调用的工具。
        return self  # 返回当前实例。


class _MemoryCheckpointStorage:
    """内存对象存储桩，用于纯单测验证 MinIO 检查点续跑。"""

    def __init__(self) -> None:
        self.objects: dict[str, str] = {}

    def default_knowledge_bucket(self) -> str:
        return "knowledge-documents"

    def put_text_sync(self, key: str, content: str) -> None:
        self.objects[key] = content

    def get_text_sync(self, key: str) -> str | None:
        return self.objects.get(key)

    def list_keys_sync(self, prefix: str) -> list[str]:
        return sorted(k for k in self.objects if k.startswith(prefix))

    def _delete_prefix_sync(self, bucket: str, prefix: str) -> None:
        for k in [key for key in self.objects if key.startswith(prefix)]:
            self.objects.pop(k, None)


# 校验 PostgreSQL 通知提交后只唤醒归属用户的 SSE 订阅。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
async def test_knowledge_sse_updates_only_the_owner_after_commit():  # 验证 knowledge sse updates only the owner after commit 场景。
    notifications = KnowledgeNotifications()  # 建立知识库变更通知协调器，结果存入notifications。
    request = SimpleNamespace(app=SimpleNamespace(state=SimpleNamespace(  # 创建 SimpleNamespace 实例，结果存入当前请求。
        session_revocations=SessionRevocations(),  # 注册 SSE 的撤销跟踪。
        knowledge_notifications=notifications,  # 为调用传入 knowledge_notifications。
    )))  # 结束 SimpleNamespace 的参数列表。
    owner_stream = knowledge_events(request, AccessIdentity(71, uuid.uuid4()))  # knowledge_events 的结果，结果存入owner_stream。
    authorization = patch('app.modules.auth.streams.authorized_user', new=AsyncMock(return_value=object()))  # 本用例隔离真实会话鉴权。
    authorization.start()  # 允许模拟账号直接订阅。
    listener = asyncio.create_task(notifications.listen())  # 启动独立的协程任务，结果存入listener。
    try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
        with notifications.subscribe(72) as other:  # 在受控上下文中subscribe 的结果，退出时自动清理。
            assert (await anext(owner_stream)).event == "knowledge_ready"  # 验证等待anext 的结果的 event等于「knowledge_ready」。
            # 验证等待wait_for 的结果的 event等于「knowledge_changed」。
            assert (await asyncio.wait_for(anext(owner_stream), timeout=3)).event == "knowledge_changed"
            assert other.is_set()  # 初次建立 PostgreSQL 监听时各订阅同步一次快照
            other.clear()  # 执行 clear 步骤。
            async with open_session() as session:  # 在受控上下文中打开独立的短生命周期会话，退出时自动清理。
                await notify_ingestion_change(session, 71)  # 等待notify_ingestion_change 的结果完成。
                await session.commit()  # 等待提交事务并持久化操作完成。
            # 验证等待wait_for 的结果的 event等于「knowledge_changed」。
            assert (await asyncio.wait_for(anext(owner_stream), timeout=3)).event == "knowledge_changed"
            assert not other.is_set()  # 验证反向条件，防止不应发生的行为。
    finally:  # 无论任务成功、异常或取消，都执行资源收尾。
        await owner_stream.aclose()  # 等待关闭异步资源完成。
        authorization.stop()  # 恢复真实会话查询。
        listener.cancel()  # 向异步任务发送取消信号。
        with pytest.raises(asyncio.CancelledError):  # 在受控上下文中raises 的结果，退出时自动清理。
            await listener  # 等待listener完成。
        await close_database()  # 等待释放业务数据库连接池完成。


# 在测试客户端轮询持久快照以等候异步 Worker。生产页面由通知流触发更新。
def _wait_for_document(client, headers, kb_id, doc_id, *, strategies: IngestionStrategies | None = None):
    if strategies is None:
        strategies = IngestionStrategies(
            parse=parse_document_to_markdown,
            normalize_titles=normalize_document_headings,
            chunker=ParentChildSplitter(),
            open_index=open_vector_index,
        )
    deadline = time.monotonic() + 15  # 设置deadline。
    while time.monotonic() < deadline:  # 继续迭代，直到条件变化：monotonic 的结果小于deadline。
        response = client.get("/api/knowledge/list", headers=headers)  # 查找指定键并允许按默认值处理缺失，结果存入HTTP 响应。
        response.raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
        kb = next(item for item in response.json() if item["kb_id"] == kb_id)  # 读取迭代器中的首个匹配值，结果存入kb。
        doc = next(item for item in kb["documents"] if item["doc_id"] == doc_id)  # 读取迭代器中的首个匹配值，结果存入doc。
        if doc["status"] != "processing":  # 仅当条件成立时执行：doc中指定的项不同于「processing」。
            return doc  # 返回doc。
        client.portal.call(_process_next, Event(), refresh_model_catalog, strategies)
    pytest.fail(f"等待文档 {doc_id} 入库超时")  # 调用 fail 处理当前值。


# 覆盖解析上限错误及长输出跳过额外标题整理的保护。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
async def test_mineru_page_limit_and_long_document(tmp_path):  # 验证 mineru page limit and long document 场景。
    with PdfWriter() as writer:  # 在受控上下文中创建 PdfWriter 实例，退出时自动清理。
        writer.add_blank_page(width=100, height=100)  # 调用 add_blank_page 处理当前值。
        writer.write(tmp_path / "book.pdf")  # 调用 write 处理当前值。
    source = tmp_path / "book.pdf"
    with (  # 在受控上下文中object 的结果，退出时自动清理。
        patch("app.modules.knowledge.ingestion.parsers.MinerU") as mineru,  # 使用patch作为当前表达式的输入。
        patch("app.modules.knowledge.ingestion.titles.get_role_model") as optimize,
    ):  # 上下文全部进入后执行下面的步骤。
        result = mineru.return_value.extract.return_value  # 设置result。
        result.state = "failed"  # 设置result.state。
        result.error = "number of pages exceeds limit (200 pages), please split the file and try again"  # 设置result.error。
        with pytest.raises(DocumentParseError, match="200 pages"):  # 在受控上下文中raises 的结果，退出时自动清理。
            await parse_document_to_markdown(source, mineru_token="test-token")
        result.state = "done"  # 设置result.state。
        result.markdown = "正文" * 20000  # 设置result.markdown。
        raw = await parse_document_to_markdown(source, mineru_token="test-token")
        assert raw == result.markdown
        assert await normalize_document_headings(source, raw, 1) == raw
        optimize.assert_not_called()  # 核对该依赖没有执行。


@pytest.mark.asyncio
async def test_heading_normalization_preserves_verbatim_content_and_line_endings(tmp_path):
    path = tmp_path / "book.pdf"
    nested_code = "# Guide\n\n1. Sample\n\n    ```sh\n   # keep\n    ```"
    raw_html = "# Guide\n\n<pre>\n# keep\n</pre>"
    plain = "# Guide\r\n\r\n### Section\u2028Body\r\n"
    unicode_separator = "# Guide\nParagraph\u2028# keep\n"
    model = MagicMock()
    model.ainvoke = AsyncMock(side_effect=[
        SimpleNamespace(content=nested_code.replace("# keep", "## keep")),
        SimpleNamespace(content="# Guide\n\n## Section\u2028Body"),
        SimpleNamespace(content=unicode_separator.replace("# keep", "## keep")),
    ])
    with patch("app.modules.knowledge.ingestion.titles.get_role_model", return_value=model) as resolve:
        assert await normalize_document_headings(path, raw_html, 1) == raw_html
        resolve.assert_not_called()
        assert await normalize_document_headings(path, nested_code, 1) == nested_code
        assert await normalize_document_headings(path, plain, 1) == plain.replace("### Section", "## Section")
        assert await normalize_document_headings(path, unicode_separator, 1) == unicode_separator


# 使用包含目录书签的临时 PDF，检查解析批次和最终正文的原序。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
# 验证 long pdf uses bookmark boundary before semantic chunking 场景。
async def test_long_pdf_uses_bookmark_boundary_before_semantic_chunking(tmp_path):
    path = tmp_path / "book.pdf"  # 设置path。
    with PdfWriter() as writer:  # 在受控上下文中创建 PdfWriter 实例，退出时自动清理。
        for _ in range(7):  # 逐项处理range 的结果中的 _。
            writer.add_blank_page(width=100, height=100)  # 调用 add_blank_page 处理当前值。
        writer.add_outline_item("第二章", 4)  # 调用 add_outline_item 处理当前值。
        writer.write(path)  # 调用 write 处理当前值。

    batches = []  # 设置batches。
    def extract(part, **kwargs):  # 声明 extract 入口，具体输入和返回值由签名约束。
        with open(part, "rb") as stream:  # 在受控上下文中open 的结果，退出时自动清理。
            batches.append(len(PdfReader(stream).pages))  # 把当前项追加到末尾。
        return MagicMock(state="done", markdown=f"# 第{len(batches)}章" + "原文" * 3000)  # 返回创建 MagicMock 实例。

    with (  # 在受控上下文中object 的结果，退出时自动清理。
        patch("app.modules.knowledge.ingestion.parsers.MINERU_PAGE_LIMIT", 5),  # 使用固定值明确本项参数。
        patch("app.modules.knowledge.ingestion.parsers.MinerU") as mineru,  # 使用patch作为当前表达式的输入。
    ):  # 上下文全部进入后执行下面的步骤。
        mineru.return_value.extract.side_effect = extract  # 设置mineru.return_value.extract.side_effect。
        markdown = await parse_document_to_markdown(path, mineru_token="test-token")  # 等待parse_document_to_markdown 的结果，结果存入markdown。
    assert batches == [4, 3]  # 验证batches等于有序列表。
    assert markdown.index("# 第1章") < markdown.index("# 第2章")  # 验证index 的结果小于index 的结果。
    assert path.is_file()  # 验证is_file 的结果满足本用例的预期。


# 上游页数限制时细分对应区间，最终原页内容保持连续。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
async def test_pdf_retries_only_page_limit_with_smaller_batches(tmp_path):  # 验证 pdf retries only page limit with smaller batches 场景。
    path = tmp_path / "book.pdf"  # 设置path。
    with PdfWriter() as writer:  # 在受控上下文中创建 PdfWriter 实例，退出时自动清理。
        for width in range(101, 108):  # 逐项处理range 的结果中的 width。
            writer.add_blank_page(width=width, height=100)  # 调用 add_blank_page 处理当前值。
        writer.write(path)  # 调用 write 处理当前值。

    attempts = []  # 设置attempts。

    def extract(part, **kwargs):  # 声明 extract 入口，具体输入和返回值由签名约束。
        with open(part, "rb") as stream:  # 在受控上下文中open 的结果，退出时自动清理。
            pages = [int(page.mediabox.width) for page in PdfReader(stream).pages]  # 设置pages。
        attempts.append(pages)  # 把当前项追加到末尾。
        if len(pages) > 3:  # 仅当条件成立时执行：统计元素数量大于3。
            return MagicMock(state="failed", error="number of pages exceeds limit (3 pages)")  # 返回创建 MagicMock 实例。
        return MagicMock(state="done", markdown=", ".join(map(str, pages)))  # 返回创建 MagicMock 实例。

    with (  # 在受控上下文中object 的结果，退出时自动清理。
        patch("app.modules.knowledge.ingestion.parsers.MinerU") as mineru,  # 使用patch作为当前表达式的输入。
    ):  # 上下文全部进入后执行下面的步骤。
        mineru.return_value.extract.side_effect = extract  # 设置mineru.return_value.extract.side_effect。
        markdown = await parse_document_to_markdown(path, mineru_token="test-token")  # 等待parse_document_to_markdown 的结果，结果存入markdown。

    assert list(map(len, attempts)) == [7, 3, 3, 1]  # 验证展开为列表等于有序列表。
    assert markdown == "101, 102, 103\n\n104, 105, 106\n\n107"  # 验证markdown等于「101, 102, 103 104, 105, …」。


# 验证父章节路径与子块元数据连接，召回可以定位原文。
def test_parent_child_splitter_preserves_hierarchy_and_metadata():  # 验证父章节路径与子块元数据连接，召回可以定位原文。
    """验证父子切分器按 Markdown 标题生成父块，并把章节路径注入子块与标量元数据"""
    sample_md = (  # 保存 sample_md 使用的原始文本模板。
        "# 第一章 平台架构\n"  # 附加这行文字到当前模板或固定值。
        "## 1.1 分层原则\n"  # 附加这行文字到当前模板或固定值。
        "严格遵循 modules -> (agents, rag, infra) -> core 单向依赖。\n\n"  # 附加这行文字到当前模板或固定值。
        "## 1.2 双库存储\n"  # 附加这行文字到当前模板或固定值。
        "父块写入 PostgreSQL 保存完整上下文，子块写入 Milvus 3.0 执行混合检索。\n"  # 附加这行文字到当前模板或固定值。
    )  # 结束参数声明，进入函数体。
    kb_id = uuid.uuid4()  # 生成独立的随机标识，结果存入知识库 ID。
    doc_id = uuid.uuid4()  # 生成独立的随机标识，结果存入文档 ID。
    parents, children = ParentChildSplitter.split(  # split 的结果，结果存入(parents, children)。
        sample_md,  # 使用sample_md作为当前表达式的输入。
        user_id=7,  # 提供账户 ID。
        kb_id=kb_id,  # 提供知识库 ID。
        doc_id=doc_id,  # 提供文档 ID。
        chunk_strategy="parent_child_markdown",  # 为调用传入 chunk_strategy。
        child_chunk_size=128,  # 为调用传入 child_chunk_size。
        child_chunk_overlap=20,  # 为调用传入 child_chunk_overlap。
    )  # 结束 ParentChildSplitter.split 的参数列表。

    assert len(parents) == 2  # 验证统计元素数量等于2。
    assert parents[0].section_path == ["第一章 平台架构", "1.1 分层原则"]  # 验证章节层级等于有序列表。
    assert parents[1].section_path == ["第一章 平台架构", "1.2 双库存储"]  # 验证章节层级等于有序列表。
    assert len(children) >= 2  # 验证统计元素数量至少为2。
    first = children[0]
    assert (first.user_id, first.kb_id, first.doc_id, first.parent_id) == (7, kb_id, doc_id, parents[0].id)
    assert first.content.startswith("第一章 平台架构 > 1.1 分层原则")


# 停机和错误后保留已经确认的短批次，续跑时只重试未处理的原页。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
async def test_pdf_checkpoint_resumes_after_pause_and_failure(tmp_path):  # 验证 pdf checkpoint resumes after pause and failure 场景。
    source = tmp_path / "book.pdf"  # 设置source。
    with PdfWriter() as writer:  # 在受控上下文中创建 PdfWriter 实例，退出时自动清理。
        for width in range(101, 106):  # 逐项处理range 的结果中的 width。
            writer.add_blank_page(width=width, height=100)  # 调用 add_blank_page 处理当前值。
        writer.write(source)  # 调用 write 处理当前值。

    stop = Event()  # 创建 Event 实例，结果存入stop。
    storage = _MemoryCheckpointStorage()
    prefix = "_checkpoints/book/"
    checkpoint = ParseCheckpoint(prefix, stop, storage=storage)  # type: ignore[arg-type]
    attempts = []  # 设置attempts。

    def extract(part, **kwargs):  # 声明 extract 入口，具体输入和返回值由签名约束。
        with open(part, "rb") as stream:  # 在受控上下文中open 的结果，退出时自动清理。
            pages = [int(page.mediabox.width) for page in PdfReader(stream).pages]  # 设置pages。
        attempts.append(pages)  # 把当前项追加到末尾。
        if len(attempts) == 1:  # 仅当条件成立时执行：统计元素数量等于1。
            stop.set()  # 设置标志或创建去重集合。
        elif len(attempts) == 2:  # 仅当条件成立时执行：统计元素数量等于2。
            return MagicMock(state="failed", error="OCR 测试故障")  # 返回创建 MagicMock 实例。
        return MagicMock(state="done", markdown=", ".join(map(str, pages)))  # 返回创建 MagicMock 实例。

    with (  # 在受控上下文中object 的结果，退出时自动清理。
        patch("app.modules.knowledge.ingestion.parsers.MINERU_PAGE_LIMIT", 2),  # 使用固定值明确本项参数。
        patch("app.modules.knowledge.ingestion.parsers.MinerU") as mineru,  # 使用patch作为当前表达式的输入。
    ):  # 上下文全部进入后执行下面的步骤。
        mineru.return_value.extract.side_effect = extract  # 设置mineru.return_value.extract.side_effect。
        with pytest.raises(ParsePaused):  # 在受控上下文中raises 的结果，退出时自动清理。
            await parse_document_to_markdown(source, checkpoint=checkpoint, mineru_token="test-token")  # 等待parse_document_to_markdown 的结果完成。
        assert checkpoint.progress() == (2, 5)  # 验证progress 的结果等于有序元组。
        with pytest.raises(DocumentParseError, match="第 3–4 页"):  # 在受控上下文中raises 的结果，退出时自动清理。
            await parse_document_to_markdown(
                source, checkpoint=ParseCheckpoint(prefix, storage=storage), mineru_token="test-token",  # type: ignore[arg-type]
            )
        # 等待parse_document_to_markdown 的结果，结果存入markdown。
        markdown = await parse_document_to_markdown(
            source, checkpoint=ParseCheckpoint(prefix, storage=storage), mineru_token="test-token",  # type: ignore[arg-type]
        )

    assert attempts == [[101, 102], [103, 104], [103, 104], [105]]  # 验证attempts等于有序列表。
    assert markdown == "101, 102\n\n103, 104\n\n105"  # 验证markdown等于「101, 102 103, 104 105」。
    assert checkpoint.progress() == (5, 5)  # 验证progress 的结果等于有序元组。


# 极长标题和无分隔符正文也必须遵守子块硬上限。
def test_long_heading_and_unbroken_body_fit_chunk_limits():  # 极长标题和无分隔符正文也必须遵守子块硬上限。
    parents, children = ParentChildSplitter.split(  # split 的结果，结果存入(parents, children)。
        "# " + "题" * 200 + "\n" + "文" * 4000,  # 使用固定值明确本项参数。
        user_id=1, kb_id=uuid.uuid4(), doc_id=uuid.uuid4(),  # 提供账户 ID。
        chunk_strategy="parent_child_markdown", child_chunk_size=128, child_chunk_overlap=20,  # 为调用传入 child_chunk_size。
    )  # 结束 ParentChildSplitter.split 的参数列表。
    assert parents and children  # 验证parents且children满足本用例的预期。
    assert all(len(chunk.content) <= 2200 for chunk in parents)  # 验证all 的结果满足本用例的预期。
    assert all(len(chunk.content) <= 128 for chunk in children)
    assert parents[0].section_path == ["题" * 200]  # 验证章节层级等于有序列表。


# 获取索引相关模型时要求显式型号或职责。
def test_embedding_and_reranker_forbid_implicit_default():  # 获取索引相关模型时要求显式型号或职责。
    """验证向量与重排模型获取函数强制显式传参，禁止空参回退"""
    with pytest.raises(TypeError):  # 在受控上下文中raises 的结果，退出时自动清理。
        get_embedding_model()  # type: ignore[call-arg]
    with pytest.raises(TypeError):  # 在受控上下文中raises 的结果，退出时自动清理。
        get_reranker()  # type: ignore[call-arg]
    with pytest.raises(ValueError):  # 在受控上下文中raises 的结果，退出时自动清理。
        get_role_embedding("", user_id=1)  # 读取 role_embedding。
    with pytest.raises(ValueError):  # 在受控上下文中raises 的结果，退出时自动清理。
        get_role_reranker("   ", user_id=1)  # 读取 role_reranker。


# 跟踪上传、确认、部分成功、失败重试和完成，验证同一个文档 ID 与既有批次仍可用。
def test_pdf_retry_endpoint_keeps_document_and_completed_pages(tmp_path, configure_ollama_catalog):  # 跟踪上传、确认、部分成功、失败重试和完成，验证同一个文档 ID 与既有批次仍可用。
    source = tmp_path / "book.pdf"  # 设置source。
    with PdfWriter() as writer:  # 在受控上下文中创建 PdfWriter 实例，退出时自动清理。
        for _ in range(3):  # 逐项处理range 的结果中的 _。
            writer.add_blank_page(width=100, height=100)  # 调用 add_blank_page 处理当前值。
        writer.write(source)  # 调用 write 处理当前值。

    attempts = []  # 设置attempts。
    # 创建 ChunkingConfig 实例，结果存入defaults。
    defaults = ChunkingConfig(chunk_strategy="parent_child_markdown", child_chunk_size=500, child_chunk_overlap=50)
    advisor = MagicMock()  # 创建 MagicMock 实例，结果存入advisor。
    recommendation_call = advisor.with_structured_output.return_value.ainvoke = AsyncMock(  # 创建 AsyncMock 实例，结果存入recommendation_call。
        return_value=ChunkingRecommendation(chunking=defaults, reason="页数统计不足以判断章节结构，保留默认参数。"),  # 提供本次入库的分块策略。
    )  # 结束 AsyncMock 的参数列表。

    def extract(part, **kwargs):  # 声明 extract 入口，具体输入和返回值由签名约束。
        with open(part, "rb") as stream:  # 在受控上下文中open 的结果，退出时自动清理。
            attempts.append(len(PdfReader(stream).pages))  # 把当前项追加到末尾。
        if len(attempts) == 2:  # 仅当条件成立时执行：统计元素数量等于2。
            return MagicMock(state="failed", error="OCR 测试故障")  # 返回创建 MagicMock 实例。
        return MagicMock(state="done", markdown="# 章节\n正文示例")  # 返回创建 MagicMock 实例。

    chunker = Mock(wraps=ParentChildSplitter())
    normalize = AsyncMock(side_effect=TimeoutError)
    strategies = IngestionStrategies(
        parse=parse_document_to_markdown,
        normalize_titles=normalize,
        chunker=chunker,
        open_index=AsyncMock(return_value=AsyncMock()),
    )
    with (  # 在受控上下文中object 的结果，退出时自动清理。
        patch("app.modules.knowledge.ingestion.parsers.MINERU_PAGE_LIMIT", 2),  # 使用固定值明确本项参数。
        patch("app.modules.knowledge.ingestion.parsers.MinerU") as mineru,  # 使用patch作为当前表达式的输入。
        patch("app.modules.knowledge.ingestion.chunking.get_role_model", return_value=advisor),  # 为调用传入 return_value。
        TestClient(app) as client,  # 使用FastAPI 应用作为当前表达式的输入。
    ):  # 上下文全部进入后执行下面的步骤。
        mineru.return_value.extract.side_effect = extract  # 设置mineru.return_value.extract.side_effect。
        creds = {"username": f"rag_retry_{uuid.uuid4().hex}", "password": "password123"}  # 设置creds。
        client.post("/api/auth/register", json=creds).raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
        token = client.post("/api/auth/login", json=creds).json()["access_token"]  # 设置token。
        headers = {"Authorization": f"Bearer {token}"}
        configure_ollama_catalog(client, headers)
        kb_id = client.post("/api/knowledge/create", json={"name": "重试测试"}, headers=headers).json()["kb_id"]  # 设置知识库 ID。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            response = client.post(  # post 的结果，结果存入HTTP 响应。
                "/api/knowledge/document-upload", data={"kb_id": kb_id},  # 为调用传入 data。
                files={"file": ("book.pdf", source.read_bytes(), "application/pdf")}, headers=headers,  # 为调用传入 headers。
            )  # 结束 client.post 的参数列表。
            assert response.status_code == 201  # 验证HTTP 状态码等于201。
            assert response.json()["status"] == "uploaded"  # 验证json 的结果中指定的项等于「uploaded」。
            doc_id = response.json()["doc_id"]  # 设置文档 ID。
            recommended = client.post(  # post 的结果，结果存入recommended。
                "/api/knowledge/document-recommend-chunking", json={"doc_id": doc_id}, headers=headers,  # 为调用传入 headers。
            )  # 结束 client.post 的参数列表。
            assert recommended.status_code == 200  # 验证HTTP 状态码等于200。
            profile = json.loads(recommendation_call.await_args.args[0][-1].content)["structure"]  # 设置profile。
            assert profile == {"page_count": 3, "has_pdf_outline": False}  # 验证profile等于键值映射。
            mineru.assert_not_called()  # 核对该依赖没有执行。
            submitted = client.post("/api/knowledge/document-ingest", json={"doc_id": doc_id}, headers=headers)  # post 的结果，结果存入submitted。
            assert submitted.status_code == 202  # 验证HTTP 状态码等于202。
            failed = _wait_for_document(client, headers, kb_id, doc_id, strategies=strategies)  # _wait_for_document 的结果，结果存入failed。
            assert (failed["status"], failed["pages_done"], failed["pages_total"]) == ("failed", 2, 3)  # 验证有序元组等于有序元组。
            assert "第 3–3 页" in failed["error_message"]  # 验证「第 3–3 页」属于failed中指定的项。
            retry = client.post("/api/knowledge/document-retry", json={"doc_id": doc_id}, headers=headers)  # post 的结果，结果存入retry。
            assert retry.status_code == 202  # 验证HTTP 状态码等于202。
            assert retry.json()["doc_id"] == doc_id  # 验证json 的结果中指定的项等于文档 ID。
            ready = _wait_for_document(client, headers, kb_id, doc_id, strategies=strategies)  # _wait_for_document 的结果，结果存入ready。
            assert ready["status"] == "ready", ready  # 验证ready中指定的项等于「ready」。
            assert attempts == [2, 1, 1]  # 验证attempts等于有序列表。
            normalize.assert_awaited_once()
            chunker.split.assert_called_once()  # 执行 assert_called_once 步骤。
            assert chunker.split.call_args.kwargs["child_chunk_size"] == defaults.child_chunk_size  # 验证具名参数中指定的项等于defaults的 child_chunk_size。

            # 失败与重试分开记录，且重试沿用原始分块快照和嵌入模型。
            with connect(settings.db.checkpoint_url) as connection:  # 在受控上下文中connect 的结果，退出时自动清理。
                jobs = connection.execute(  # fetchall 的结果，结果存入jobs。
                    "SELECT status, chunking, embedding_model, error_message, started_at, finished_at "  # 附加这行文字到当前模板或固定值。
                    "FROM knowledge.ingestion_jobs WHERE doc_id = %s ORDER BY id",  # 附加这行文字到当前模板或固定值。
                    (uuid.UUID(doc_id),),  # 使用uuid作为当前表达式的输入。
                ).fetchall()  # 补全当前多行表达式的组成项。
            assert [job[0] for job in jobs] == ["failed", "succeeded"]  # 验证逐项生成的列表等于有序列表。
            assert jobs[0][1:3] == jobs[1][1:3]  # 验证jobs中指定的项中指定的项等于jobs中指定的项中指定的项。
            assert jobs[0][3] == failed["error_message"] and jobs[1][3] is None  # 验证jobs中指定的项中指定的项等于failed中指定的项且jobs中指定的项中指定的项指向空值满足本用例的预期。
            assert all(started <= finished for *_, started, finished in jobs)  # 验证all 的结果满足本用例的预期。
        finally:  # 无论任务成功、异常或取消，都执行资源收尾。
            client.post("/api/knowledge/delete", json={"kb_id": kb_id}, headers=headers).raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。


def _register_alternate_embedding(client, headers):
    catalog = client.get("/api/models/list", headers=headers)
    catalog.raise_for_status()
    platform = next(row for row in catalog.json()["platforms"] if row["provider"] == "ollama")
    client.post("/api/models/create", headers=headers, json={
        "platform_id": platform["id"],
        "upstream_name": "fixture-alternate-embedding",
        "display_name": "Alternate embedding",
        "kind": "embedding",
        "dimensions": 1024,
    }).raise_for_status()


# 真实向量链路覆盖索引、召回、禁用、对话引用和删除。
def test_live_rag_lifecycle_and_agent_retrieval(configure_ollama_catalog):
    """端到端集成测试（真实 PostgreSQL + Milvus 3.0 + Ollama Embedding）：
    建库 -> MinerU 无 Token 报错校验 -> 上传 MD -> 混合检索 -> 停用/启用切换 -> 对话工具召回 -> 删除清理
    """
    sample_markdown = (  # encode 的结果，结果存入sample_markdown。
        "# 第三章 安全与鉴权规范\n"  # 附加这行文字到当前模板或固定值。
        "## 3.1 令牌校验规则\n"  # 附加这行文字到当前模板或固定值。
        "全站业务接口必须携带 JWT Bearer Token，且所有涉及 thread_id 或 kb_id 的操作均校验归属权。\n\n"  # 附加这行文字到当前模板或固定值。
        "## 3.2 违约审计条款\n"  # 附加这行文字到当前模板或固定值。
        "若发生未授权越权访问尝试，系统必须返回 HTTP 404 或 401，并写入结构化安全告警日志（code=AUTH_AUDIT_ALERT）。\n"  # 附加这行文字到当前模板或固定值。
    ).encode("utf-8")  # 附加这行文字到当前模板或固定值。

    with TestClient(app) as client:  # 在受控上下文中创建 TestClient 实例，退出时自动清理。
        # 1. 注册登录
        username = f"rag_tester_{uuid.uuid4().hex[:8]}"  # 设置username。
        client.post("/api/auth/register", json={"username": username, "password": "password123"})  # 调用 post 处理当前值。
        token = client.post(  # 设置token。
            "/api/auth/login",  # 附加这行文字到当前模板或固定值。
            json={"username": username, "password": "password123"},  # 为调用传入 json。
        ).json()["access_token"]  # 附加这行文字到当前模板或固定值。
        headers = {"Authorization": f"Bearer {token}"}
        configure_ollama_catalog(client, headers)

        # 2. 创建知识库
        created = client.post(  # post 的结果，结果存入created。
            "/api/knowledge/create",  # 附加这行文字到当前模板或固定值。
            json={"name": "安全规范测试库", "description": "RAG 端到端自动化验证"},  # 为调用传入 json。
            headers=headers,  # 为调用传入 headers。
        )  # 结束 client.post 的参数列表。
        assert created.status_code == 200  # 验证HTTP 状态码等于200。
        kb_id = created.json()["kb_id"]  # 设置知识库 ID。
        _register_alternate_embedding(client, headers)
        catalog = client.get("/api/meta/models", headers=headers).json()["role_options"]  # 设置catalog。
        embeddings = next(role["models"] for role in catalog if role["kind"] == "embedding")  # 读取迭代器中的首个匹配值，结果存入embeddings。
        indexed_model = created.json()["config"]["embedding_model"]  # 设置indexed_model。
        alternate = next(model for model in embeddings if model != indexed_model)  # 读取迭代器中的首个匹配值，结果存入alternate。

        # 3. PDF 可以提前上传，确认入库时校验 MinerU 配置。
        if True:  # 新账号未配置个人 MinerU Token 时应拒绝确认入库。
            pdf_res = client.post(  # post 的结果，结果存入pdf_res。
                "/api/knowledge/document-upload",  # 附加这行文字到当前模板或固定值。
                data={"kb_id": kb_id},  # 为调用传入 data。
                files={"file": ("spec.pdf", b"%PDF-1.4 fake", "application/pdf")},  # 为调用传入 files。
                headers=headers,  # 为调用传入 headers。
            )  # 结束 client.post 的参数列表。
            assert pdf_res.status_code == 201  # 验证HTTP 状态码等于201。
            pdf_id = pdf_res.json()["doc_id"]  # 设置pdf_id。
            rejected = client.post("/api/knowledge/document-ingest", json={"doc_id": pdf_id}, headers=headers)  # post 的结果，结果存入rejected。
            assert rejected.status_code == 400  # 验证HTTP 状态码等于400。
            assert rejected.json()["code"] == "MINERU_TOKEN_MISSING"  # 验证json 的结果中指定的项等于「MINERU_TOKEN_MISSING」。
            client.post("/api/knowledge/document-delete", json={"doc_id": pdf_id}, headers=headers).raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。

        # 4. 上传 Markdown 文档 -> 真实切分、Ollama 向量化、写入 Milvus 3.0 与 PG 父块表
        up_res = client.post(  # post 的结果，结果存入up_res。
            "/api/knowledge/document-upload",  # 附加这行文字到当前模板或固定值。
            data={"kb_id": kb_id},  # 为调用传入 data。
            files={"file": ("security_spec.md", sample_markdown, "text/markdown")},  # 为调用传入 files。
            headers=headers,  # 为调用传入 headers。
        )  # 结束 client.post 的参数列表。
        assert up_res.status_code == 201  # 验证HTTP 状态码等于201。
        assert up_res.json()["status"] == "uploaded"  # 验证json 的结果中指定的项等于「uploaded」。
        submitted = client.post(  # post 的结果，结果存入submitted。
            "/api/knowledge/document-ingest", json={"doc_id": up_res.json()["doc_id"]}, headers=headers,  # 为调用传入 headers。
        )  # 结束 client.post 的参数列表。
        assert submitted.status_code == 202  # 验证HTTP 状态码等于202。
        assert submitted.json()["ingest_stage"] == "queued"  # 验证json 的结果中指定的项等于「queued」。
        doc = _wait_for_document(client, headers, kb_id, up_res.json()["doc_id"])  # _wait_for_document 的结果，结果存入doc。
        assert doc["status"] == "ready", doc  # 验证doc中指定的项等于「ready」。
        assert doc["parent_chunks"] == 2  # 验证doc中指定的项等于2。
        assert doc["child_chunks"] >= 2  # 验证doc中指定的项至少为2。
        doc_id = doc["doc_id"]  # 设置文档 ID。
        rejected_config = client.post(  # post 的结果，结果存入rejected_config。
            "/api/knowledge/update-config", headers=headers,  # 为调用传入 headers。
            json={"kb_id": kb_id, "config": {**created.json()["config"], "embedding_model": alternate}},  # 为调用传入 json。
        )  # 结束 client.post 的参数列表。
        assert rejected_config.status_code == 409  # 验证HTTP 状态码等于409。
        assert rejected_config.json()["code"] == "EMBEDDING_INDEX_CONFLICT"  # 验证json 的结果中指定的项等于「EMBEDDING_INDEX_CONFLICT」。

        # 5. 调用混合检索验证父块召回
        ret_res = client.post(  # post 的结果，结果存入ret_res。
            "/api/knowledge/retrieve",  # 附加这行文字到当前模板或固定值。
            json={"query": "越权访问时告警日志错误码是什么", "kb_ids": [kb_id], "top_k": 2},  # 为调用传入 json。
            headers=headers,  # 为调用传入 headers。
        )  # 结束 client.post 的参数列表。
        assert ret_res.status_code == 200  # 验证HTTP 状态码等于200。
        hits = ret_res.json()  # json 的结果，结果存入hits。
        assert len(hits) >= 1  # 验证统计元素数量至少为1。
        assert hits[0]["file_name"] == "security_spec.md"  # 验证hits中指定的项中指定的项等于「security_spec.md」。
        assert "AUTH_AUDIT_ALERT" in hits[0]["content"]  # 验证「AUTH_AUDIT_ALERT」属于hits中指定的项中指定的项。
        assert hits[0]["score"] > 0  # 验证hits中指定的项中指定的项大于0。

        # 6. 停用文档应即时屏蔽检索命中；重新启用后立即恢复
        toggle_off = client.post(  # post 的结果，结果存入toggle_off。
            "/api/knowledge/document-toggle",  # 附加这行文字到当前模板或固定值。
            json={"doc_id": doc_id, "enabled": False},  # 为调用传入 json。
            headers=headers,  # 为调用传入 headers。
        )  # 结束 client.post 的参数列表。
        assert toggle_off.status_code == 200  # 验证HTTP 状态码等于200。
        assert toggle_off.json()["enabled"] is False  # 验证json 的结果中指定的项指向假。

        ret_disabled = client.post(  # post 的结果，结果存入ret_disabled。
            "/api/knowledge/retrieve",  # 附加这行文字到当前模板或固定值。
            json={"query": "AUTH_AUDIT_ALERT", "kb_ids": [kb_id]},  # 为调用传入 json。
            headers=headers,  # 为调用传入 headers。
        )  # 结束 client.post 的参数列表。
        assert ret_disabled.status_code == 200  # 验证HTTP 状态码等于200。
        assert ret_disabled.json() == []  # 验证json 的结果等于有序列表。

        toggle_on = client.post(  # post 的结果，结果存入toggle_on。
            "/api/knowledge/document-toggle",  # 附加这行文字到当前模板或固定值。
            json={"doc_id": doc_id, "enabled": True},  # 为调用传入 json。
            headers=headers,  # 为调用传入 headers。
        )  # 结束 client.post 的参数列表。
        assert toggle_on.status_code == 200  # 验证HTTP 状态码等于200。
        assert toggle_on.json()["enabled"] is True  # 验证json 的结果中指定的项指向真。

        config = {**created.json()["config"], "query_strategy": "multi_query"}  # 设置执行配置。
        configured = client.post(  # post 的结果，结果存入configured。
            "/api/knowledge/update-config", json={"kb_id": kb_id, "config": config}, headers=headers,  # 为调用传入 headers。
        )  # 结束 client.post 的参数列表。
        assert configured.status_code == 200  # 验证HTTP 状态码等于200。
        assert configured.json()["config"]["query_strategy"] == "multi_query"  # 验证json 的结果中指定的项中指定的项等于「multi_query」。
        query_plan = AsyncMock(return_value=QueryExpansion(queries=["审计日志错误码", "AUTH_AUDIT_ALERT"]))  # 创建 AsyncMock 实例，结果存入query_plan。
        expansion_model = MagicMock()  # 创建 MagicMock 实例，结果存入expansion_model。
        # 设置expansion_model.with_structured_output.return_value.ainvoke。
        expansion_model.with_structured_output.return_value.ainvoke = query_plan
        with patch("app.modules.knowledge.retrieval.query_expansion.get_role_model", return_value=expansion_model):  # 在受控上下文中patch 的结果，退出时自动清理。
            expanded = client.post(  # post 的结果，结果存入expanded。
                "/api/knowledge/retrieve",  # 附加这行文字到当前模板或固定值。
                json={"query": "越权访问时告警日志错误码是什么", "kb_ids": [kb_id]},  # 为调用传入 json。
                headers=headers,  # 为调用传入 headers。
            )  # 结束 client.post 的参数列表。
        assert expanded.status_code == 200  # 验证HTTP 状态码等于200。
        assert expanded.json()[0]["parent_id"] == hits[0]["parent_id"]  # 验证json 的结果中指定的项中指定的项等于hits中指定的项中指定的项。

        # 7. 验证通过对话流 + RuntimeContext.kb_ids 调通 normal -> search_knowledge_base -> review_node
        thread_id = client.post("/api/chat-thread/create", json={"title": "RAG 对话测试"}, headers=headers).json()["thread_id"]  # 设置会话 ID。
        rejected_run = client.post(  # post 的结果，结果存入rejected_run。
            "/api/chat/stream", headers=headers,  # 为调用传入 headers。
            json={  # 为调用传入 json。
                "thread_id": thread_id, "kb_ids": [kb_id],  # 将会话 ID加入当前映射。
                "message": "检索告警错误码", "models": {"embedding": alternate},  # 将消息正文加入当前映射。
            },  # 结束当前键值映射。
        )  # 结束 client.post 的参数列表。
        assert rejected_run.status_code == 409  # 验证HTTP 状态码等于409。
        assert rejected_run.json()["code"] == "EMBEDDING_INDEX_CONFLICT"  # 验证json 的结果中指定的项等于「EMBEDDING_INDEX_CONFLICT」。

        fake_kb_llm = _ToolFakeLLM(  # _ToolFakeLLM 的结果，结果存入fake_kb_llm。
            responses=[  # 为调用传入 responses。
                AIMessage(  # 使用AIMessage作为当前表达式的输入。
                    content="",  # 提供正文内容。
                    id="kb_progress_msg",  # 为调用传入 id。
                    tool_calls=[{  # 为调用传入 tool_calls。
                        "id": "tc_progress",  # 将id加入当前映射。
                        "name": "report_progress",  # 将name加入当前映射。
                        "args": {"text": "我会先查阅已挂载的规范。"},  # 将调用参数加入当前映射。
                    }],  # 结束当前键值映射。
                ),  # 结束 AIMessage 的参数列表。
                AIMessage(  # 使用AIMessage作为当前表达式的输入。
                    content="",  # 提供正文内容。
                    id="kb_tc_msg",  # 为调用传入 id。
                    tool_calls=[  # 为调用传入 tool_calls。
                        {  # 补充当前集合的这一项。
                            "id": "tc_rag_1",  # 将id加入当前映射。
                            "name": "search_knowledge_base",  # 将name加入当前映射。
                            "args": {"query": "越权访问告警错误码"},  # 将调用参数加入当前映射。
                        }  # 结束当前键值映射。
                    ],  # 结束当前集合。
                ),  # 结束 AIMessage 的参数列表。
                AIMessage(content="根据《security_spec.md》3.2 章节，越权访问会写入 AUTH_AUDIT_ALERT 日志。", id="kb_final_msg"),  # 为调用传入 id。
            ]  # 结束当前集合。
        )  # 结束 _ToolFakeLLM 的参数列表。
        # 只替换模型策略，继续使用真实检查点和知识库检索。
        strategies = WorkflowStrategies(
            intent=AsyncMock(return_value=RouteDecision(branch="normal", reason="查询知识库")),
            reply_model=lambda _role, _model: fake_kb_llm,
            review=AsyncMock(return_value=ReviewDecision(passed=True, comment="依据准确")),
        )
        with patch("app.modules.knowledge.retrieval.query_expansion.get_role_model", return_value=expansion_model):
            original_execution = client.app.state.execution  # 设置original_execution。
            client.app.state.execution = RunExecution(
                build_main_graph(client.app.state.checkpointer, strategies=strategies),
            )
            try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
                stream_res = client.post(  # post 的结果，结果存入stream_res。
                    "/api/chat/stream",  # 附加这行文字到当前模板或固定值。
                    json={  # 为调用传入 json。
                        "thread_id": thread_id,  # 将会话 ID加入当前映射。
                        "message": "越权访问会记录什么日志错误码？",  # 将消息正文加入当前映射。
                        "kb_ids": [kb_id],  # 将知识库 ID 列表加入当前映射。
                        "models": {"embedding": indexed_model},  # 将models加入当前映射。
                    },  # 结束当前键值映射。
                    headers=headers,  # 为调用传入 headers。
                )  # 结束 client.post 的参数列表。
            finally:  # 无论任务成功、异常或取消，都执行资源收尾。
                client.app.state.execution = original_execution  # 设置client.app.state.execution。

        assert stream_res.status_code == 200  # 验证HTTP 状态码等于200。
        assert query_plan.await_count == 2  # 验证query_plan的 await_count等于2。
        assert stream_res.text.index("event: progress") < stream_res.text.index("event: tool_call")  # 验证index 的结果小于index 的结果。
        assert "search_knowledge_base" in stream_res.text  # 验证「search_knowledge_base」属于stream_res的 text。
        assert "AUTH_AUDIT_ALERT" in stream_res.text  # 验证「AUTH_AUDIT_ALERT」属于stream_res的 text。
        # 验证「"status": "completed"」属于stream_res的 text或「"status":"completed"」属于stream_res的 t…。
        assert '"status": "completed"' in stream_res.text or '"status":"completed"' in stream_res.text

        tool_results = [  # 设置tool_results。
            json.loads(frame.split("data: ", 1)[1])  # 使用固定值明确本项参数。
            for frame in stream_res.text.replace("\r\n", "\n").split("\n\n")  # 持续消费当前序列的元素。
            if frame.startswith("event: tool_result\n")  # 为当前结果应用过滤条件。
        ]  # 上下文全部进入后执行下面的步骤。
        source = tool_results[0]["sources"][0]  # 设置source。
        assert source["doc_id"] == doc_id  # 验证source中指定的项等于文档 ID。
        assert source["kb_id"] == kb_id  # 验证source中指定的项等于知识库 ID。
        assert source["content"] and source["section_path"]  # 验证source中指定的项且source中指定的项满足本用例的预期。
        assert "#source-" + source["parent_id"] in tool_results[0]["output"]  # 验证按运算规则计算的值属于tool_results中指定的项中指定的项。
        history = client.get("/api/chat-thread/messages", headers=headers, params={  # json 的结果，结果存入history。
            "thread_id": thread_id,  # 将会话 ID加入当前映射。
        }).json()  # 补充当前集合的这一项。
        calls = [call for msg in history["messages"] for call in msg["tool_calls"]]  # 设置calls。
        assert calls[0]["sources"] == tool_results[0]["sources"]  # 验证calls中指定的项中指定的项等于tool_results中指定的项中指定的项。
        progress = [item for msg in history["messages"] for item in msg["progress"]]  # 设置progress。
        assert progress == [{"progress_id": "tc_progress", "text": "我会先查阅已挂载的规范。"}]  # 验证progress等于有序列表。
        saved_user = next(msg for msg in history["messages"] if msg["role"] == "user")  # 读取迭代器中的首个匹配值，结果存入saved_user。
        terminal = next(  # 读取迭代器中的首个匹配值，结果存入terminal。
            json.loads(frame.split("data: ", 1)[1])  # 使用固定值明确本项参数。
            for frame in stream_res.text.replace("\r\n", "\n").split("\n\n")  # 持续消费当前序列的元素。
            if frame.startswith("event: done\n")  # 为当前结果应用过滤条件。
        )  # 结束 next 的参数列表。
        assert saved_user["duration_ms"] == terminal["duration_ms"]  # 验证saved_user中指定的项等于terminal中指定的项。
        assert terminal["duration_ms"] > 0  # 验证terminal中指定的项大于0。

        # 8. 清理测试会话与知识库
        client.post("/api/chat-thread/delete", json={"thread_id": thread_id}, headers=headers)  # 调用 post 处理当前值。
        del_kb = client.post("/api/knowledge/delete", json={"kb_id": kb_id}, headers=headers)  # post 的结果，结果存入del_kb。
        assert del_kb.status_code == 200  # 验证HTTP 状态码等于200。


# 建议只传结构统计，采纳只影响当前文档，向量模型按确认时的库设置。
def test_uploaded_document_can_adopt_recommendation_and_latest_embedding(configure_ollama_catalog):  # 建议只传结构统计，采纳只影响当前文档，向量模型按确认时的库设置。
    store = AsyncMock()  # 创建 AsyncMock 实例，结果存入store。
    store.search.return_value = []  # 设置store.search.return_value。
    suggestion = ChunkingRecommendation(  # 创建 ChunkingRecommendation 实例，结果存入suggestion。
        chunking=ChunkingConfig(  # 提供本次入库的分块策略。
            chunk_strategy="recursive_character", child_chunk_size=256, child_chunk_overlap=32,  # 为调用传入 child_chunk_size。
        ),  # 结束 ChunkingConfig 的参数列表。
        reason="结构统计可用于选择较短的递归切片。",  # 为调用传入 reason。
    )  # 结束 ChunkingRecommendation 的参数列表。
    advisor = MagicMock()  # 创建 MagicMock 实例，结果存入advisor。
    invocation = advisor.with_structured_output.return_value.ainvoke = AsyncMock(  # 创建 AsyncMock 实例，结果存入invocation。
        side_effect=[TimeoutError(), suggestion],  # 为调用传入 side_effect。
    )  # 结束 AsyncMock 的参数列表。
    chunker = Mock(wraps=ParentChildSplitter())
    ingest_store = AsyncMock(return_value=store)
    strategies = IngestionStrategies(
        parse=parse_document_to_markdown,
        normalize_titles=normalize_document_headings,
        chunker=chunker,
        open_index=ingest_store,
    )
    with (  # 在受控上下文中patch 的结果，退出时自动清理。
        patch("app.modules.knowledge.ingestion.chunking.get_role_model", return_value=advisor) as get_advisor,  # 为调用传入 return_value。
        # 为调用传入 return_value。
        patch("app.modules.knowledge.vector_cleanup.get_embedding_store", new=AsyncMock(return_value=store)) as delete_store,  # 为调用传入 return_value。
        # 为调用传入 return_value。
        patch("app.modules.knowledge.retrieval.retriever.get_embedding_store", new=AsyncMock(return_value=store)) as search_store,
        TestClient(app) as client,  # 使用FastAPI 应用作为当前表达式的输入。
    ):  # 上下文全部进入后执行下面的步骤。
        creds = {"username": f"rag_models_{uuid.uuid4().hex}", "password": "password123"}  # 设置creds。
        client.post("/api/auth/register", json=creds).raise_for_status()  # 让 HTTP 非成功响应立即导致测试失败。
        token = client.post("/api/auth/login", json=creds).json()["access_token"]  # 设置token。
        headers = {"Authorization": f"Bearer {token}"}
        configure_ollama_catalog(client, headers)
        kb = client.post("/api/knowledge/create", json={"name": "向量模型测试"}, headers=headers).json()  # json 的结果，结果存入kb。
        upload = client.post(  # post 的结果，结果存入upload。
            "/api/knowledge/document-upload", data={"kb_id": kb["kb_id"]},  # 为调用传入 data。
            files={"file": ("private-name.md", "# 说明\n不传给建议模型的原文。".encode(), "text/markdown")},  # 为调用传入 files。
            headers=headers,  # 为调用传入 headers。
        )  # 结束 client.post 的参数列表。
        assert upload.status_code == 201  # 验证HTTP 状态码等于201。
        assert upload.json()["status"] == "uploaded"  # 验证json 的结果中指定的项等于「uploaded」。
        doc_id = upload.json()["doc_id"]  # 设置文档 ID。
        get_advisor.assert_not_called()  # 核对该依赖没有执行。

        _register_alternate_embedding(client, headers)
        catalog = client.get("/api/meta/models", headers=headers).json()["role_options"]  # 设置catalog。
        embeddings = next(role["models"] for role in catalog if role["kind"] == "embedding")  # 读取迭代器中的首个匹配值，结果存入embeddings。
        alternate = next(model for model in embeddings if model != kb["config"]["embedding_model"])  # 读取迭代器中的首个匹配值，结果存入alternate。
        config = {**kb["config"], "embedding_model": alternate}  # 设置执行配置。
        # post 的结果，结果存入changed。
        changed = client.post("/api/knowledge/update-config", json={"kb_id": kb["kb_id"], "config": config}, headers=headers)
        assert changed.status_code == 200  # 验证HTTP 状态码等于200。
        assert changed.json()["config"]["embedding_model"] == alternate  # 验证json 的结果中指定的项中指定的项等于alternate。

        advisor_path = "/api/knowledge/document-recommend-chunking"  # 设置advisor_path。
        unavailable = client.post(advisor_path, json={"doc_id": doc_id}, headers=headers)  # post 的结果，结果存入unavailable。
        assert unavailable.status_code == 503  # 验证HTTP 状态码等于503。
        recommendation = client.post(advisor_path, json={"doc_id": doc_id}, headers=headers)  # post 的结果，结果存入recommendation。
        assert recommendation.status_code == 200  # 验证HTTP 状态码等于200。
        assert recommendation.json() == suggestion.model_dump()  # 验证json 的结果等于投影为普通数据。
        payload = invocation.await_args.args[0][-1].content  # 设置结构化载荷。
        assert json.loads(payload)["structure"]["sample_markdown_headings"] == 1  # 验证loads 的结果中指定的项中指定的项等于1。
        assert "private-name" not in payload and "不传给建议模型的原文" not in payload  # 验证「private-name」不在结构化载荷且「不传给建议模型的原文」不在结构化载荷满足本用例的预期。
        status = client.get("/api/knowledge/list", headers=headers).json()[0]["documents"][0]  # 设置当前状态。
        assert status["status"] == "uploaded" and status["ingest_stage"] is None  # 验证当前状态中指定的项等于「uploaded」且当前状态中指定的项指向空值满足本用例的预期。
        ingest_store.assert_not_awaited()  # 执行 assert_not_awaited 步骤。

        ingest_path = "/api/knowledge/document-ingest"  # 设置ingest_path。
        unsafe = {**suggestion.chunking.model_dump(), "embedding_model": alternate}  # 设置unsafe。
        assert client.post(ingest_path, json={"doc_id": doc_id, "chunking": unsafe}, headers=headers).status_code == 422  # 验证HTTP 状态码等于422。
        request = {"doc_id": doc_id, "chunking": suggestion.chunking.model_dump()}  # 设置当前请求。
        submitted = client.post(ingest_path, json=request, headers=headers)  # post 的结果，结果存入submitted。
        assert submitted.status_code == 202  # 验证HTTP 状态码等于202。
        doc = _wait_for_document(client, headers, kb["kb_id"], doc_id, strategies=strategies)  # _wait_for_document 的结果，结果存入doc。
        assert doc["status"] == "ready"  # 验证doc中指定的项等于「ready」。
        assert client.post(ingest_path, json=request, headers=headers).status_code == 202  # 验证HTTP 状态码等于202。
        ingest_store.assert_awaited_once()  # 唯一一次向量配置解析。
        assert ingest_store.await_args.args[0] == alternate  # 使用确认入库时的模型。  # 核对仅一次异步调用且参数完整匹配。
        store.write.assert_awaited_once()  # 核对协程恰好被等待一次。
        chunker.split.assert_called_once()  # 执行 assert_called_once 步骤。
        assert chunker.split.call_args.kwargs["chunk_strategy"] == "recursive_character"  # 验证具名参数中指定的项等于「recursive_character」。
        assert chunker.split.call_args.kwargs["child_chunk_size"] == 256  # 验证具名参数中指定的项等于256。
        kb_after = client.get("/api/knowledge/list", headers=headers).json()[0]  # 设置kb_after。
        assert kb_after["config"]["child_chunk_size"] == kb["config"]["child_chunk_size"]  # 验证kb_after中指定的项中指定的项等于kb中指定的项中指定的项。

        result = client.post(  # post 的结果，结果存入result。
            "/api/knowledge/retrieve", json={"kb_ids": [kb["kb_id"]], "query": "说明"}, headers=headers,  # 为调用传入 headers。
        )  # 结束 client.post 的参数列表。
        assert result.status_code == 200  # 验证HTTP 状态码等于200。
        search_store.assert_awaited_once_with(alternate, catalog=ANY)  # 核对仅一次异步调用且参数完整匹配。

        assert client.post("/api/knowledge/delete", json={"kb_id": kb["kb_id"]}, headers=headers).status_code == 200  # 验证HTTP 状态码等于200。
        delete_store.assert_awaited_once_with(alternate, catalog=ANY)  # 核对仅一次异步调用且参数完整匹配。
