# 回归测试重点为输入校验、安全的检查点读取、检索配置和文件体积边界。

import io
from pathlib import Path
from unittest.mock import AsyncMock, MagicMock, patch
from uuid import uuid4

from fastapi import UploadFile
from fastapi.testclient import TestClient
from langchain_core.documents import Document
from pydantic import ValidationError
import pytest

from app.core.config import settings
from app.core.exceptions import ApplicationError
from app.main import app
from app.modules.auth.schemas import RegisterRequest
from app.modules.conversations.schemas import RenameThreadRequest
from app.modules.knowledge.schemas import CreateKnowledgeBaseRequest, KnowledgeRetrievalConfig
from app.modules.knowledge.service import KnowledgeService
from app.modules.knowledge.ingestion.parse_checkpoint import ParseCheckpoint
from app.modules.knowledge.retrieval.retriever import HybridParentRetriever
from app.modules.knowledge.retrieval.repository import KnowledgeIndexConfig


# 防止空白用户名、会话标题与库名称通过 HTTP 校验。
def test_whitespace_only_inputs_rejected_by_schemas():
    with pytest.raises(ValidationError):
        RegisterRequest(username="   ", password="password123")
    with pytest.raises(ValidationError):
        RenameThreadRequest(thread_id=uuid4(), title="   ")
    with pytest.raises(ValidationError):
        CreateKnowledgeBaseRequest(name="   ", description="ok")


# 非法重叠窗口在建库或确认前被拒绝。
def test_chunk_overlap_must_be_less_than_chunk_size():
    with pytest.raises(ValidationError):
        KnowledgeRetrievalConfig(
            child_chunk_size=200,
            child_chunk_overlap=200,
            embedding_model="text-embedding-v4",
            rerank_model="gte-rerank-v2",
        )


# 异常的检查点文件名与页数元数据不应被当成有效解析结果。
def test_parse_checkpoint_ignores_malformed_filenames_and_pages_txt(tmp_path: Path):
    source = tmp_path / "sample.pdf"
    source.write_bytes(b"%PDF-1.4")
    cp = ParseCheckpoint(source)
    cp.path.mkdir(parents=True, exist_ok=True)
    (cp.path / "not-a-number.md").write_text("garbage", encoding="utf-8")
    (cp.path / "0000000000-0000000010.md").write_text("ok", encoding="utf-8")
    (cp.path / "pages.txt").write_text("corrupted", encoding="utf-8")

    assert len(cp.batches()) == 1
    assert cp.progress() == (None, None)

    (cp.path / "pages.txt").write_text("25", encoding="utf-8")
    assert cp.progress() == (10, 25)


# 调用方缺省的选项由主库配置补齐。
@pytest.mark.asyncio
async def test_retriever_uses_kb_config_when_flags_unspecified():
    kb_id = uuid4()
    parent_id = uuid4()
    fake_store = MagicMock()
    fake_store.search = AsyncMock(
        return_value=[(Document(page_content="片段", metadata={"parent_id": str(parent_id)}), 0.88)]
    )
    fake_parent = MagicMock(
        id=parent_id,
        kb_id=kb_id,
        doc_id=uuid4(),
        file_name="manual.md",
        section_path=["第1章"],
        content="完整章节内容",
    )

    with (
        patch(
            "app.modules.knowledge.retrieval.retriever.ParentChunkRepository.fetch_scoped_configs",
            new=AsyncMock(return_value=[KnowledgeIndexConfig(kb_id, {
                "hybrid_bm25": False, "rerank_enabled": False, "embedding_index_model": "test",
            })]),
        ),
        patch("app.modules.knowledge.retrieval.retriever.get_embedding_store", new=AsyncMock(return_value=fake_store)),
        patch(
            "app.modules.knowledge.retrieval.retriever.ParentChunkRepository.fetch_enabled_isolated",
            new=AsyncMock(return_value=[fake_parent]),
        ),
    ):
        chunks = await HybridParentRetriever().retrieve(
            user_id=1,
            query="测试",
            kb_ids=[kb_id],
            top_k=50,  # 应被自动钳位到 20
        )

    assert len(chunks) == 1
    fake_store.search.assert_awaited_once()
    call_kwargs = fake_store.search.call_args.kwargs
    assert call_kwargs["hybrid_bm25"] is False
    assert call_kwargs["fetch_k"] == 60  # max(20 * 3, 12)


# FastAPI 校验错误遵循统一错误码与详情字段。
def test_validation_error_returns_unified_protocol_body():
    client = TestClient(app)
    resp = client.post("/api/auth/register", json={"username": "   ", "password": "123"})
    assert resp.status_code == 422
    body = resp.json()
    assert body["code"] == "VALIDATION_ERROR"
    assert "message" in body
    assert isinstance(body["detail"], list)


# 超过体积限制时返回明确 HTTP 状态并清理不完整文件。
@pytest.mark.asyncio
async def test_upload_exceeding_max_size_returns_413(monkeypatch, tmp_path: Path):
    monkeypatch.setattr(settings.rag, "max_upload_size_bytes", 1024)
    monkeypatch.setattr(settings.rag, "storage_dir", str(tmp_path))

    kb_id = uuid4()
    fake_kb = MagicMock(
        id=kb_id,
        config={
            "chunk_strategy": "parent_child_markdown",
            "child_chunk_size": 500,
            "child_chunk_overlap": 50,
            "embedding_model": "text-embedding-v4",
            "hybrid_bm25": True,
            "rerank_enabled": True,
            "rerank_model": "gte-rerank-v2",
            "top_k": 4,
        },
    )
    service = KnowledgeService(MagicMock())
    service.repo = MagicMock()
    service.repo.get_owned_kb = AsyncMock(return_value=fake_kb)

    upload = UploadFile(file=io.BytesIO(b"a" * 2048), filename="big.txt")
    with pytest.raises(ApplicationError) as exc_info:
        await service.upload_document(user_id=1, kb_id=kb_id, upload_file=upload)

    assert exc_info.value.status_code == 413
    assert exc_info.value.code == "FILE_TOO_LARGE"
    # 确认超限写入产生的半截文件已被自动清理
    assert list(tmp_path.rglob("*.txt")) == []
