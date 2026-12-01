# 覆盖分阶段上传、PDF 检查点、模型建议、Milvus 父子检索与来源传递。部分用例使用真实 PostgreSQL 和向量服务。

import asyncio
import json
import sys
import time
from unittest.mock import AsyncMock, MagicMock, patch
import uuid
from threading import Event
from types import SimpleNamespace

from pypdf import PdfReader, PdfWriter
from fastapi.testclient import TestClient
from langchain_core.language_models.fake_chat_models import FakeMessagesListChatModel
from langchain_core.messages import AIMessage
import pytest

from app.modules.runs.engine.schemas import ReviewDecision
from app.core.config import settings
from app.infra.llm import (
    get_embedding_model,
    get_reranker,
    get_role_embedding,
    get_role_reranker,
)
from app.main import app
from app.infra.database import close_database, open_session
from app.modules.knowledge.notifications import KnowledgeNotifications, notify_ingestion_change
from app.modules.knowledge.router import knowledge_events
from app.modules.knowledge.ingestion.splitter import ParentChildSplitter
from app.modules.knowledge.ingestion.chunking import ChunkingConfig, ChunkingRecommendation
from app.modules.knowledge.exceptions import DocumentParseError
from app.modules.knowledge.ingestion.parsers import parse_document_to_markdown
from app.modules.knowledge.retrieval.query_expansion import QueryExpansion
from app.modules.knowledge.ingestion.parse_checkpoint import ParseCheckpoint, ParsePaused


if sys.platform == "win32":
    asyncio.set_event_loop_policy(asyncio.WindowsSelectorEventLoopPolicy())


class _ToolFakeLLM(FakeMessagesListChatModel):
    def bind_tools(self, tools, **kwargs):
        return self


# 校验 PostgreSQL 通知提交后只唤醒归属用户的 SSE 订阅。
@pytest.mark.asyncio
async def test_knowledge_sse_updates_only_the_owner_after_commit():
    notifications = KnowledgeNotifications()
    request = SimpleNamespace(app=SimpleNamespace(state=SimpleNamespace(
        knowledge_notifications=notifications,
    )))
    owner_stream = knowledge_events(request, 71)
    listener = asyncio.create_task(notifications.listen())
    try:
        with notifications.subscribe(72) as other:
            assert (await anext(owner_stream)).event == "knowledge_ready"
            assert (await asyncio.wait_for(anext(owner_stream), timeout=3)).event == "knowledge_changed"
            assert other.is_set()  # 初次建立 PostgreSQL 监听时各订阅同步一次快照
            other.clear()
            async with open_session() as session:
                await notify_ingestion_change(session, 71)
                await session.commit()
            assert (await asyncio.wait_for(anext(owner_stream), timeout=3)).event == "knowledge_changed"
            assert not other.is_set()
    finally:
        await owner_stream.aclose()
        listener.cancel()
        with pytest.raises(asyncio.CancelledError):
            await listener
        await close_database()


# 在测试客户端轮询持久快照以等候异步 Worker。生产页面由通知流触发更新。
def _wait_for_document(client, headers, kb_id, doc_id):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        response = client.get("/api/knowledge/list", headers=headers)
        response.raise_for_status()
        kb = next(item for item in response.json() if item["kb_id"] == kb_id)
        doc = next(item for item in kb["documents"] if item["doc_id"] == doc_id)
        if doc["status"] != "processing":
            return doc
        time.sleep(0.1)
    pytest.fail(f"等待文档 {doc_id} 入库超时")


# 覆盖解析上限错误及长输出跳过额外标题整理的保护。
@pytest.mark.asyncio
async def test_mineru_page_limit_and_long_document(tmp_path):
    with PdfWriter() as writer:
        writer.add_blank_page(width=100, height=100)
        writer.write(tmp_path / "book.pdf")
    with (
        patch.object(settings.rag, "mineru_token", "test"),
        patch("app.modules.knowledge.ingestion.parsers.MinerU") as mineru,
        patch("app.modules.knowledge.ingestion.parsers._optimize_markdown_headings") as optimize,
    ):
        result = mineru.return_value.extract.return_value
        result.state = "failed"
        result.error = "number of pages exceeds limit (200 pages), please split the file and try again"
        with pytest.raises(DocumentParseError, match="200 pages"):
            await parse_document_to_markdown(tmp_path / "book.pdf")
        result.state = "done"
        result.markdown = "正文" * 20000
        assert await parse_document_to_markdown(tmp_path / "book.pdf") == result.markdown
        optimize.assert_not_called()


# 使用包含目录书签的临时 PDF，检查解析批次和最终正文的原序。
@pytest.mark.asyncio
async def test_long_pdf_uses_bookmark_boundary_before_semantic_chunking(tmp_path):
    path = tmp_path / "book.pdf"
    with PdfWriter() as writer:
        for _ in range(7):
            writer.add_blank_page(width=100, height=100)
        writer.add_outline_item("第二章", 4)
        writer.write(path)

    batches = []
    def extract(part, **kwargs):
        with open(part, "rb") as stream:
            batches.append(len(PdfReader(stream).pages))
        return MagicMock(state="done", markdown=f"# 第{len(batches)}章" + "原文" * 3000)

    with (
        patch.object(settings.rag, "mineru_token", "test"),
        patch("app.modules.knowledge.ingestion.parsers.MINERU_PAGE_LIMIT", 5),
        patch("app.modules.knowledge.ingestion.parsers.MinerU") as mineru,
    ):
        mineru.return_value.extract.side_effect = extract
        markdown = await parse_document_to_markdown(path)
    assert batches == [4, 3]
    assert markdown.index("# 第1章") < markdown.index("# 第2章")
    assert path.is_file()


# 上游页数限制时细分对应区间，最终原页内容保持连续。
@pytest.mark.asyncio
async def test_pdf_retries_only_page_limit_with_smaller_batches(tmp_path):
    path = tmp_path / "book.pdf"
    with PdfWriter() as writer:
        for width in range(101, 108):
            writer.add_blank_page(width=width, height=100)
        writer.write(path)

    attempts = []

    def extract(part, **kwargs):
        with open(part, "rb") as stream:
            pages = [int(page.mediabox.width) for page in PdfReader(stream).pages]
        attempts.append(pages)
        if len(pages) > 3:
            return MagicMock(state="failed", error="number of pages exceeds limit (3 pages)")
        return MagicMock(state="done", markdown=", ".join(map(str, pages)))

    with (
        patch.object(settings.rag, "mineru_token", "test"),
        patch("app.modules.knowledge.ingestion.parsers.MinerU") as mineru,
        patch("app.modules.knowledge.ingestion.parsers._optimize_markdown_headings", side_effect=lambda text: text),
    ):
        mineru.return_value.extract.side_effect = extract
        markdown = await parse_document_to_markdown(path)

    assert list(map(len, attempts)) == [7, 3, 3, 1]
    assert markdown == "101, 102, 103\n\n104, 105, 106\n\n107"


# 验证父章节路径与子块元数据连接，召回可以定位原文。
def test_parent_child_splitter_preserves_hierarchy_and_metadata():
    """验证父子切分器按 Markdown 标题生成父块，并把章节路径注入子块与标量元数据"""
    sample_md = (
        "# 第一章 平台架构\n"
        "## 1.1 分层原则\n"
        "严格遵循 modules -> (agents, rag, infra) -> core 单向依赖。\n\n"
        "## 1.2 双库存储\n"
        "父块写入 PostgreSQL 保存完整上下文，子块写入 Milvus 3.0 执行混合检索。\n"
    )
    kb_id = uuid.uuid4()
    doc_id = uuid.uuid4()
    parents, children = ParentChildSplitter.split(
        sample_md,
        user_id=7,
        kb_id=kb_id,
        doc_id=doc_id,
        file_name="arch.md",
        chunk_strategy="parent_child_markdown",
        child_chunk_size=128,
        child_chunk_overlap=20,
    )

    assert len(parents) == 2
    assert parents[0].section_path == ["第一章 平台架构", "1.1 分层原则"]
    assert parents[1].section_path == ["第一章 平台架构", "1.2 双库存储"]
    assert len(children) >= 2
    assert children[0].metadata == {
        "user_id": 7,
        "kb_id": str(kb_id),
        "doc_id": str(doc_id),
        "parent_id": str(parents[0].id),
    }
    assert children[0].page_content.startswith("第一章 平台架构 > 1.1 分层原则")


# 停机和错误后保留已经确认的短批次，续跑时只重试未处理的原页。
@pytest.mark.asyncio
async def test_pdf_checkpoint_resumes_after_pause_and_failure(tmp_path):
    source = tmp_path / "book.pdf"
    with PdfWriter() as writer:
        for width in range(101, 106):
            writer.add_blank_page(width=width, height=100)
        writer.write(source)

    stop = Event()
    checkpoint = ParseCheckpoint(source, stop)
    attempts = []

    def extract(part, **kwargs):
        with open(part, "rb") as stream:
            pages = [int(page.mediabox.width) for page in PdfReader(stream).pages]
        attempts.append(pages)
        if len(attempts) == 1:
            stop.set()
        elif len(attempts) == 2:
            return MagicMock(state="failed", error="OCR 测试故障")
        return MagicMock(state="done", markdown=", ".join(map(str, pages)))

    with (
        patch.object(settings.rag, "mineru_token", "test"),
        patch("app.modules.knowledge.ingestion.parsers.MINERU_PAGE_LIMIT", 2),
        patch("app.modules.knowledge.ingestion.parsers.MinerU") as mineru,
        patch("app.modules.knowledge.ingestion.parsers._optimize_markdown_headings", side_effect=lambda text: text),
    ):
        mineru.return_value.extract.side_effect = extract
        with pytest.raises(ParsePaused):
            await parse_document_to_markdown(source, checkpoint=checkpoint)
        assert checkpoint.progress() == (2, 5)
        with pytest.raises(DocumentParseError, match="第 3–4 页"):
            await parse_document_to_markdown(source, checkpoint=ParseCheckpoint(source))
        markdown = await parse_document_to_markdown(source, checkpoint=ParseCheckpoint(source))

    assert attempts == [[101, 102], [103, 104], [103, 104], [105]]
    assert markdown == "101, 102\n\n103, 104\n\n105"
    assert checkpoint.progress() == (5, 5)


# 极长标题和无分隔符正文也必须遵守子块硬上限。
def test_long_heading_and_unbroken_body_fit_chunk_limits():
    parents, children = ParentChildSplitter.split(
        "# " + "题" * 200 + "\n" + "文" * 4000,
        user_id=1, kb_id=uuid.uuid4(), doc_id=uuid.uuid4(), file_name="long.md",
        chunk_strategy="parent_child_markdown", child_chunk_size=128, child_chunk_overlap=20,
    )
    assert parents and children
    assert all(len(chunk.content) <= 2200 for chunk in parents)
    assert all(len(chunk.page_content) <= 128 for chunk in children)
    assert parents[0].section_path == ["题" * 200]


# 获取索引相关模型时要求显式型号或职责。
def test_embedding_and_reranker_forbid_implicit_default():
    """验证向量与重排模型获取函数强制显式传参，禁止空参回退"""
    with pytest.raises(TypeError):
        get_embedding_model()  # type: ignore[call-arg]
    with pytest.raises(TypeError):
        get_reranker()  # type: ignore[call-arg]
    with pytest.raises(ValueError):
        get_role_embedding("")
    with pytest.raises(ValueError):
        get_role_reranker("   ")


# 跟踪上传、确认、部分成功、失败重试和完成，验证同一个文档 ID 与既有批次仍可用。
def test_pdf_retry_endpoint_keeps_document_and_completed_pages(tmp_path):
    source = tmp_path / "book.pdf"
    with PdfWriter() as writer:
        for _ in range(3):
            writer.add_blank_page(width=100, height=100)
        writer.write(source)

    attempts = []
    defaults = ChunkingConfig(chunk_strategy="parent_child_markdown", child_chunk_size=500, child_chunk_overlap=50)
    advisor = MagicMock()
    recommendation_call = advisor.with_structured_output.return_value.ainvoke = AsyncMock(
        return_value=ChunkingRecommendation(chunking=defaults, reason="页数统计不足以判断章节结构，保留默认参数。"),
    )

    def extract(part, **kwargs):
        with open(part, "rb") as stream:
            attempts.append(len(PdfReader(stream).pages))
        if len(attempts) == 2:
            return MagicMock(state="failed", error="OCR 测试故障")
        return MagicMock(state="done", markdown="# 章节\n正文示例")

    with (
        patch.object(settings.rag, "mineru_token", "test"),
        patch("app.modules.knowledge.ingestion.parsers.MINERU_PAGE_LIMIT", 2),
        patch("app.modules.knowledge.ingestion.parsers.MinerU") as mineru,
        patch("app.modules.knowledge.ingestion.parsers._optimize_markdown_headings", side_effect=lambda text: text),
        patch("app.modules.knowledge.ingestion.chunking.get_role_model", return_value=advisor),
        patch("app.modules.knowledge.ingestion.worker.get_embedding_store", new=AsyncMock(return_value=AsyncMock())),
        patch("app.modules.knowledge.ingestion.worker.ParentChildSplitter.split", wraps=ParentChildSplitter.split) as split,
        TestClient(app) as client,
    ):
        mineru.return_value.extract.side_effect = extract
        creds = {"username": f"rag_retry_{uuid.uuid4().hex}", "password": "password123"}
        client.post("/api/auth/register", json=creds).raise_for_status()
        token = client.post("/api/auth/login", json=creds).json()["access_token"]
        headers = {"Authorization": f"Bearer {token}"}
        kb_id = client.post("/api/knowledge/create", json={"name": "重试测试"}, headers=headers).json()["kb_id"]
        try:
            response = client.post(
                "/api/knowledge/document-upload", data={"kb_id": kb_id},
                files={"file": ("book.pdf", source.read_bytes(), "application/pdf")}, headers=headers,
            )
            assert response.status_code == 201
            assert response.json()["status"] == "uploaded"
            doc_id = response.json()["doc_id"]
            recommended = client.post(
                "/api/knowledge/document-recommend-chunking", json={"doc_id": doc_id}, headers=headers,
            )
            assert recommended.status_code == 200
            profile = json.loads(recommendation_call.await_args.args[0][-1].content)["structure"]
            assert profile == {"page_count": 3, "has_pdf_outline": False}
            mineru.assert_not_called()
            submitted = client.post("/api/knowledge/document-ingest", json={"doc_id": doc_id}, headers=headers)
            assert submitted.status_code == 202
            failed = _wait_for_document(client, headers, kb_id, doc_id)
            assert (failed["status"], failed["pages_done"], failed["pages_total"]) == ("failed", 2, 3)
            assert "第 3–3 页" in failed["error_message"]
            retry = client.post("/api/knowledge/document-retry", json={"doc_id": doc_id}, headers=headers)
            assert retry.status_code == 202
            assert retry.json()["doc_id"] == doc_id
            ready = _wait_for_document(client, headers, kb_id, doc_id)
            assert ready["status"] == "ready", ready
            assert attempts == [2, 1, 1]
            split.assert_called_once()
            assert split.call_args.kwargs["child_chunk_size"] == defaults.child_chunk_size
        finally:
            client.post("/api/knowledge/delete", json={"kb_id": kb_id}, headers=headers).raise_for_status()


# 真实向量链路覆盖索引、召回、禁用、对话引用和删除。
def test_live_rag_lifecycle_and_agent_retrieval():
    """端到端集成测试（真实 PostgreSQL + Milvus 3.0 + DashScope Embedding/Rerank）：
    建库 -> MinerU 无 Token 报错校验 -> 上传 MD -> 混合检索与重排 -> 停用/启用切换 -> 对话工具召回 -> 删除清理
    """
    sample_markdown = (
        "# 第三章 安全与鉴权规范\n"
        "## 3.1 令牌校验规则\n"
        "全站业务接口必须携带 JWT Bearer Token，且所有涉及 thread_id 或 kb_id 的操作均校验归属权。\n\n"
        "## 3.2 违约审计条款\n"
        "若发生未授权越权访问尝试，系统必须返回 HTTP 404 或 401，并写入结构化安全告警日志（code=AUTH_AUDIT_ALERT）。\n"
    ).encode("utf-8")

    with TestClient(app) as client:
        # 1. 注册登录
        username = f"rag_tester_{uuid.uuid4().hex[:8]}"
        client.post("/api/auth/register", json={"username": username, "password": "password123"})
        token = client.post(
            "/api/auth/login",
            json={"username": username, "password": "password123"},
        ).json()["access_token"]
        headers = {"Authorization": f"Bearer {token}"}

        # 2. 创建知识库
        created = client.post(
            "/api/knowledge/create",
            json={"name": "安全规范测试库", "description": "RAG 端到端自动化验证"},
            headers=headers,
        )
        assert created.status_code == 200
        kb_id = created.json()["kb_id"]
        catalog = client.get("/api/meta/models", headers=headers).json()["role_options"]
        embeddings = next(role["models"] for role in catalog if role["kind"] == "embedding")
        indexed_model = created.json()["config"]["embedding_model"]
        alternate = next(model for model in embeddings if model != indexed_model)

        # 3. PDF 可以提前上传，确认入库时校验 MinerU 配置。
        with patch.object(settings.rag, "mineru_token", ""):
            pdf_res = client.post(
                "/api/knowledge/document-upload",
                data={"kb_id": kb_id},
                files={"file": ("spec.pdf", b"%PDF-1.4 fake", "application/pdf")},
                headers=headers,
            )
            assert pdf_res.status_code == 201
            pdf_id = pdf_res.json()["doc_id"]
            rejected = client.post("/api/knowledge/document-ingest", json={"doc_id": pdf_id}, headers=headers)
            assert rejected.status_code == 400
            assert rejected.json()["code"] == "MINERU_TOKEN_MISSING"
            client.post("/api/knowledge/document-delete", json={"doc_id": pdf_id}, headers=headers).raise_for_status()

        # 4. 上传 Markdown 文档 -> 真实切分、DashScope 向量化、写入 Milvus 3.0 与 PG 父块表
        up_res = client.post(
            "/api/knowledge/upload",
            data={"kb_id": kb_id},
            files={"file": ("security_spec.md", sample_markdown, "text/markdown")},
            headers=headers,
        )
        assert up_res.status_code == 201
        assert up_res.json()["status"] == "uploaded"
        submitted = client.post(
            "/api/knowledge/document-ingest", json={"doc_id": up_res.json()["doc_id"]}, headers=headers,
        )
        assert submitted.status_code == 202
        assert submitted.json()["ingest_stage"] == "queued"
        doc = _wait_for_document(client, headers, kb_id, up_res.json()["doc_id"])
        assert doc["status"] == "ready", doc
        assert doc["parent_chunks"] == 2
        assert doc["child_chunks"] >= 2
        doc_id = doc["doc_id"]
        rejected_config = client.post(
            "/api/knowledge/update-config", headers=headers,
            json={"kb_id": kb_id, "config": {**created.json()["config"], "embedding_model": alternate}},
        )
        assert rejected_config.status_code == 409
        assert rejected_config.json()["code"] == "EMBEDDING_INDEX_CONFLICT"

        # 5. 调用混合检索 + gte-rerank-v2 重排接口验证父块召回
        ret_res = client.post(
            "/api/knowledge/retrieve",
            json={"query": "越权访问时告警日志错误码是什么", "kb_ids": [kb_id], "top_k": 2},
            headers=headers,
        )
        assert ret_res.status_code == 200
        hits = ret_res.json()
        assert len(hits) >= 1
        assert hits[0]["file_name"] == "security_spec.md"
        assert "AUTH_AUDIT_ALERT" in hits[0]["content"]
        assert hits[0]["score"] > 0

        # 6. 停用文档应即时屏蔽检索命中；重新启用后立即恢复
        toggle_off = client.post(
            "/api/knowledge/document-toggle",
            json={"doc_id": doc_id, "enabled": False},
            headers=headers,
        )
        assert toggle_off.status_code == 200
        assert toggle_off.json()["enabled"] is False

        ret_disabled = client.post(
            "/api/knowledge/retrieve",
            json={"query": "AUTH_AUDIT_ALERT", "kb_ids": [kb_id]},
            headers=headers,
        )
        assert ret_disabled.status_code == 200
        assert ret_disabled.json() == []

        toggle_on = client.post(
            "/api/knowledge/document-toggle",
            json={"doc_id": doc_id, "enabled": True},
            headers=headers,
        )
        assert toggle_on.status_code == 200
        assert toggle_on.json()["enabled"] is True

        config = {**created.json()["config"], "query_strategy": "multi_query"}
        configured = client.post(
            "/api/knowledge/update-config", json={"kb_id": kb_id, "config": config}, headers=headers,
        )
        assert configured.status_code == 200
        assert configured.json()["config"]["query_strategy"] == "multi_query"
        query_plan = AsyncMock(return_value=QueryExpansion(queries=["审计日志错误码", "AUTH_AUDIT_ALERT"]))
        expansion_model = MagicMock()
        expansion_model.with_structured_output.return_value.ainvoke = query_plan
        with patch("app.modules.knowledge.retrieval.query_expansion.get_role_model", return_value=expansion_model):
            expanded = client.post(
                "/api/knowledge/retrieve",
                json={"query": "越权访问时告警日志错误码是什么", "kb_ids": [kb_id]},
                headers=headers,
            )
        assert expanded.status_code == 200
        assert expanded.json()[0]["parent_id"] == hits[0]["parent_id"]

        # 7. 验证通过对话流 + RuntimeContext.kb_ids 调通 task_agent -> search_knowledge_base -> review_node
        thread_id = client.post("/api/chat-thread/create", json={"title": "RAG 对话测试"}, headers=headers).json()["thread_id"]
        rejected_run = client.post(
            "/api/chat/stream", headers=headers,
            json={
                "thread_id": thread_id, "agent_id": "task_agent", "kb_ids": [kb_id],
                "message": "检索告警错误码", "models": {"embedding": alternate},
            },
        )
        assert rejected_run.status_code == 409
        assert rejected_run.json()["code"] == "EMBEDDING_INDEX_CONFLICT"
        spec = client.app.state.agent_registry.get("task_agent")
        assert spec is not None

        fake_kb_llm = _ToolFakeLLM(
            responses=[
                AIMessage(
                    content="",
                    id="kb_progress_msg",
                    tool_calls=[{
                        "id": "tc_progress",
                        "name": "report_progress",
                        "args": {"text": "我会先查阅已挂载的规范。"},
                    }],
                ),
                AIMessage(
                    content="",
                    id="kb_tc_msg",
                    tool_calls=[
                        {
                            "id": "tc_rag_1",
                            "name": "search_knowledge_base",
                            "args": {"query": "越权访问告警错误码"},
                        }
                    ],
                ),
                AIMessage(content="根据《security_spec.md》3.2 章节，越权访问会写入 AUTH_AUDIT_ALERT 日志。", id="kb_final_msg"),
            ]
        )
        reviewer_mock = MagicMock()
        reviewer_mock.ainvoke = AsyncMock(return_value=ReviewDecision(passed=True, comment="依据准确"))
        router_mock = MagicMock()
        router_mock.with_structured_output.return_value = reviewer_mock

        # 动态构建绑定了 mock 模型的新主图来跑 HTTP /api/chat/stream 端到端闭环（同时共用真实 Checkpointer + 真实 Milvus/PG 检索）
        with (
            patch("app.modules.runs.engine.graphs.workflows.get_role_model", return_value=fake_kb_llm),
            patch("app.modules.runs.engine.reviewer.get_role_model", return_value=router_mock),
            patch("app.modules.knowledge.retrieval.query_expansion.get_role_model", return_value=expansion_model),
        ):
            from app.modules.runs.engine.graphs.orchestrator import build_main_graph

            original_graph = spec.graph
            spec.graph = build_main_graph(client.app.state.checkpointer)
            try:
                stream_res = client.post(
                    "/api/chat/stream",
                    json={
                        "thread_id": thread_id,
                        "message": "越权访问会记录什么日志错误码？",
                        "agent_id": "task_agent",
                        "kb_ids": [kb_id],
                        "models": {"embedding": indexed_model},
                    },
                    headers=headers,
                )
            finally:
                spec.graph = original_graph

        assert stream_res.status_code == 200
        assert query_plan.await_count == 2
        assert stream_res.text.index("event: progress") < stream_res.text.index("event: tool_call")
        assert "search_knowledge_base" in stream_res.text
        assert "AUTH_AUDIT_ALERT" in stream_res.text
        assert '"status": "completed"' in stream_res.text or '"status":"completed"' in stream_res.text

        tool_results = [
            json.loads(frame.split("data: ", 1)[1])
            for frame in stream_res.text.replace("\r\n", "\n").split("\n\n")
            if frame.startswith("event: tool_result\n")
        ]
        source = tool_results[0]["sources"][0]
        assert source["doc_id"] == doc_id
        assert source["kb_id"] == kb_id
        assert source["content"] and source["section_path"]
        assert "#source-" + source["parent_id"] in tool_results[0]["output"]
        history = client.get("/api/chat-thread/messages", headers=headers, params={
            "thread_id": thread_id, "agent_id": "task_agent",
        }).json()
        calls = [call for msg in history["messages"] for call in msg["tool_calls"]]
        assert calls[0]["sources"] == tool_results[0]["sources"]
        progress = [item for msg in history["messages"] for item in msg["progress"]]
        assert progress == [{"progress_id": "tc_progress", "text": "我会先查阅已挂载的规范。"}]
        saved_user = next(msg for msg in history["messages"] if msg["role"] == "user")
        terminal = next(
            json.loads(frame.split("data: ", 1)[1])
            for frame in stream_res.text.replace("\r\n", "\n").split("\n\n")
            if frame.startswith("event: done\n")
        )
        assert saved_user["duration_ms"] == terminal["duration_ms"]
        assert terminal["duration_ms"] > 0

        # 8. 清理测试会话与知识库
        client.post("/api/chat-thread/delete", json={"thread_id": thread_id}, headers=headers)
        del_kb = client.post("/api/knowledge/delete", json={"kb_id": kb_id}, headers=headers)
        assert del_kb.status_code == 200


# 建议只传结构统计，采纳只影响当前文档，向量模型按确认时的库设置。
def test_uploaded_document_can_adopt_recommendation_and_latest_embedding():
    store = AsyncMock()
    store.search.return_value = []
    suggestion = ChunkingRecommendation(
        chunking=ChunkingConfig(
            chunk_strategy="recursive_character", child_chunk_size=256, child_chunk_overlap=32,
        ),
        reason="结构统计可用于选择较短的递归切片。",
    )
    advisor = MagicMock()
    invocation = advisor.with_structured_output.return_value.ainvoke = AsyncMock(
        side_effect=[TimeoutError(), suggestion],
    )
    with (
        patch("app.modules.knowledge.ingestion.chunking.get_role_model", return_value=advisor) as get_advisor,
        patch("app.modules.knowledge.ingestion.worker.get_embedding_store", new=AsyncMock(return_value=store)) as ingest_store,
        patch("app.modules.knowledge.ingestion.worker.ParentChildSplitter.split", wraps=ParentChildSplitter.split) as split,
        patch("app.modules.knowledge.service.get_embedding_store", new=AsyncMock(return_value=store)) as delete_store,
        patch("app.modules.knowledge.retrieval.retriever.get_embedding_store", new=AsyncMock(return_value=store)) as search_store,
        TestClient(app) as client,
    ):
        creds = {"username": f"rag_models_{uuid.uuid4().hex}", "password": "password123"}
        client.post("/api/auth/register", json=creds).raise_for_status()
        token = client.post("/api/auth/login", json=creds).json()["access_token"]
        headers = {"Authorization": f"Bearer {token}"}
        kb = client.post("/api/knowledge/create", json={"name": "向量模型测试"}, headers=headers).json()
        upload = client.post(
            "/api/knowledge/document-upload", data={"kb_id": kb["kb_id"]},
            files={"file": ("private-name.md", "# 说明\n不传给建议模型的原文。".encode(), "text/markdown")},
            headers=headers,
        )
        assert upload.status_code == 201
        assert upload.json()["status"] == "uploaded"
        doc_id = upload.json()["doc_id"]
        get_advisor.assert_not_called()

        catalog = client.get("/api/meta/models", headers=headers).json()["role_options"]
        embeddings = next(role["models"] for role in catalog if role["kind"] == "embedding")
        alternate = next(model for model in embeddings if model != kb["config"]["embedding_model"])
        config = {**kb["config"], "embedding_model": alternate}
        changed = client.post("/api/knowledge/update-config", json={"kb_id": kb["kb_id"], "config": config}, headers=headers)
        assert changed.status_code == 200
        assert changed.json()["config"]["embedding_model"] == alternate

        advisor_path = "/api/knowledge/document-recommend-chunking"
        unavailable = client.post(advisor_path, json={"doc_id": doc_id}, headers=headers)
        assert unavailable.status_code == 503
        recommendation = client.post(advisor_path, json={"doc_id": doc_id}, headers=headers)
        assert recommendation.status_code == 200
        assert recommendation.json() == suggestion.model_dump()
        payload = invocation.await_args.args[0][-1].content
        assert json.loads(payload)["structure"]["sample_markdown_headings"] == 1
        assert "private-name" not in payload and "不传给建议模型的原文" not in payload
        status = client.get("/api/knowledge/list", headers=headers).json()[0]["documents"][0]
        assert status["status"] == "uploaded" and status["ingest_stage"] is None
        ingest_store.assert_not_awaited()

        ingest_path = "/api/knowledge/document-ingest"
        unsafe = {**suggestion.chunking.model_dump(), "embedding_model": alternate}
        assert client.post(ingest_path, json={"doc_id": doc_id, "chunking": unsafe}, headers=headers).status_code == 422
        request = {"doc_id": doc_id, "chunking": suggestion.chunking.model_dump()}
        submitted = client.post(ingest_path, json=request, headers=headers)
        assert submitted.status_code == 202
        doc = _wait_for_document(client, headers, kb["kb_id"], doc_id)
        assert doc["status"] == "ready"
        assert client.post(ingest_path, json=request, headers=headers).status_code == 202
        ingest_store.assert_awaited_once_with(alternate)
        store.add_documents.assert_awaited_once()
        split.assert_called_once()
        assert split.call_args.kwargs["chunk_strategy"] == "recursive_character"
        assert split.call_args.kwargs["child_chunk_size"] == 256
        kb_after = client.get("/api/knowledge/list", headers=headers).json()[0]
        assert kb_after["config"]["child_chunk_size"] == kb["config"]["child_chunk_size"]

        result = client.post(
            "/api/knowledge/retrieve", json={"kb_ids": [kb["kb_id"]], "query": "说明"}, headers=headers,
        )
        assert result.status_code == 200
        search_store.assert_awaited_once_with(alternate)

        assert client.post("/api/knowledge/delete", json={"kb_id": kb["kb_id"]}, headers=headers).status_code == 200
        delete_store.assert_awaited_once_with(alternate)
