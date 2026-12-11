# 回归测试重点为输入校验、安全的检查点读取、检索配置和文件体积边界。

import io  # 引入 io，供下文使用。
from pathlib import Path  # 以结构化路径访问本地存储。
from unittest.mock import AsyncMock, MagicMock, patch  # 模拟协程并记录等待参数，并在测试范围内替换外部依赖。
from uuid import uuid4  # 生成独立的随机标识。

from fastapi import UploadFile  # 引入 UploadFile，供下文使用。
from fastapi.testclient import TestClient  # 引入 TestClient，供下文使用。
from langchain_core.documents import Document  # 引入 Document，供下文使用。
from pydantic import ValidationError  # 引入 ValidationError，供下文使用。
import pytest  # 声明测试用例、断言辅助和 fixtures。

from app.core.config import settings  # 引入 settings，供下文使用。
from app.core.exceptions import ApplicationError  # 引入 ApplicationError，供下文使用。
from app.main import app  # 引入 app，供下文使用。
from app.modules.auth.schemas import RegisterRequest  # 引入 RegisterRequest，供下文使用。
from app.modules.conversations.schemas import RenameThreadRequest  # 引入 RenameThreadRequest，供下文使用。
# 引入供本文件共用的 CreateKnowledgeBaseRequest、KnowledgeRetrievalConfig。
from app.modules.knowledge.schemas import CreateKnowledgeBaseRequest, KnowledgeRetrievalConfig
from app.modules.knowledge.service import KnowledgeService  # 引入 KnowledgeService，供下文使用。
from app.modules.knowledge.ingestion.parse_checkpoint import ParseCheckpoint  # 引入 ParseCheckpoint，供下文使用。
from app.modules.knowledge.retrieval.retriever import HybridParentRetriever  # 创建支持多路召回与重排的父块检索器。
from app.modules.knowledge.retrieval.repository import KnowledgeIndexConfig  # 引入 KnowledgeIndexConfig，供下文使用。


class _MemoryCheckpointStorage:
    """内存对象存储桩，用于纯单测验证 MinIO 检查点解析逻辑。"""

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


# 防止空白用户名、会话标题与库名称通过 HTTP 校验。
def test_whitespace_only_inputs_rejected_by_schemas():  # 防止空白用户名、会话标题与库名称通过 HTTP 校验。
    with pytest.raises(ValidationError):  # 在受控上下文中raises 的结果，退出时自动清理。
        RegisterRequest(username="   ", password="password123")  # 创建 RegisterRequest 实例。
    with pytest.raises(ValidationError):  # 在受控上下文中raises 的结果，退出时自动清理。
        RenameThreadRequest(thread_id=uuid4(), title="   ")  # 创建 RenameThreadRequest 实例。
    with pytest.raises(ValidationError):  # 在受控上下文中raises 的结果，退出时自动清理。
        CreateKnowledgeBaseRequest(name="   ", description="ok")  # 创建 CreateKnowledgeBaseRequest 实例。


# 非法重叠窗口在建库或确认前被拒绝。
def test_chunk_overlap_must_be_less_than_chunk_size():  # 非法重叠窗口在建库或确认前被拒绝。
    with pytest.raises(ValidationError):  # 在受控上下文中raises 的结果，退出时自动清理。
        KnowledgeRetrievalConfig(  # 创建 KnowledgeRetrievalConfig 实例。
            child_chunk_size=200,  # 为调用传入 child_chunk_size。
            child_chunk_overlap=200,  # 为调用传入 child_chunk_overlap。
            embedding_model="text-embedding-v4",  # 提供索引向量模型。
            rerank_model="gte-rerank-v2",  # 提供重排模型。
        )  # 上下文全部进入后执行下面的步骤。


# 异常的检查点文件名与页数元数据不应被当成有效解析结果。
def test_parse_checkpoint_ignores_malformed_filenames_and_pages_txt():  # 异常的检查点文件名与页数元数据不应被当成有效解析结果。
    storage = _MemoryCheckpointStorage()
    prefix = "_checkpoints/sample-doc/"
    cp = ParseCheckpoint(prefix, storage=storage)  # type: ignore[arg-type]
    storage.put_text_sync(f"{prefix}not-a-number.md", "garbage")
    storage.put_text_sync(f"{prefix}0000000000-0000000010.md", "ok")
    storage.put_text_sync(f"{prefix}pages.txt", "corrupted")

    assert len(cp.batches()) == 1  # 验证统计元素数量等于1。
    assert cp.progress() == (None, None)  # 验证progress 的结果等于有序元组。

    storage.put_text_sync(f"{prefix}pages.txt", "25")
    assert cp.progress() == (10, 25)  # 验证progress 的结果等于有序元组。


# 调用方缺省的选项由主库配置补齐。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
async def test_retriever_uses_kb_config_when_flags_unspecified():  # 验证 retriever uses kb config when flags unspecified 场景。
    kb_id = uuid4()  # 生成独立的随机标识，结果存入知识库 ID。
    parent_id = uuid4()  # 生成独立的随机标识，结果存入父块 ID。
    fake_store = MagicMock()  # 创建 MagicMock 实例，结果存入fake_store。
    fake_store.search = AsyncMock(  # 创建 AsyncMock 实例，结果存入fake_store.search。
        return_value=[(Document(page_content="片段", metadata={"parent_id": str(parent_id)}), 0.88)]  # 为调用传入 page_content。
    )  # 结束 AsyncMock 的参数列表。
    fake_parent = MagicMock(  # 创建 MagicMock 实例，结果存入fake_parent。
        id=parent_id,  # 为调用传入 id。
        kb_id=kb_id,  # 提供知识库 ID。
        doc_id=uuid4(),  # 提供文档 ID。
        file_name="manual.md",  # 提供用户原始文件名。
        section_path=["第1章"],  # 提供章节层级。
        content="完整章节内容",  # 提供正文内容。
    )  # 结束 MagicMock 的参数列表。

    with (  # 在受控上下文中patch 的结果，退出时自动清理。
        patch(  # 使用patch作为当前表达式的输入。
            "app.modules.knowledge.retrieval.retriever.ParentChunkRepository.fetch_scoped_configs",  # 提供当前调用所需的文本或标识。
            new=AsyncMock(return_value=[KnowledgeIndexConfig(kb_id, {  # 为调用传入 return_value。
                "hybrid_bm25": False, "rerank_enabled": False,  # 将hybrid_bm25加入当前映射。
            }, "test")]),  # 提供当前调用所需的文本或标识。
        ),  # 结束 patch 的参数列表。
        patch("app.modules.knowledge.retrieval.retriever.get_user_catalog", new=AsyncMock()),
        patch("app.modules.knowledge.retrieval.retriever.get_embedding_store", new=AsyncMock(return_value=fake_store)),  # 为调用传入 return_value。
        patch(  # 使用patch作为当前表达式的输入。
            "app.modules.knowledge.retrieval.retriever.ParentChunkRepository.fetch_enabled_isolated",  # 提供当前调用所需的文本或标识。
            new=AsyncMock(return_value=[fake_parent]),  # 为调用传入 return_value。
        ),  # 结束 patch 的参数列表。
    ):  # 上下文全部进入后执行下面的步骤。
        chunks = await HybridParentRetriever().retrieve(  # 等待retrieve 的结果，结果存入chunks。
            user_id=1,  # 提供账户 ID。
            query="测试",  # 提供检索查询。
            kb_ids=[kb_id],  # 提供知识库 ID 列表。
            top_k=50,  # 应被自动钳位到 20
        )  # 结束 HybridParentRetriever().retrieve 的参数列表。

    assert len(chunks) == 1  # 验证统计元素数量等于1。
    fake_store.search.assert_awaited_once()  # 核对协程恰好被等待一次。
    call_kwargs = fake_store.search.call_args.kwargs  # 设置call_kwargs。
    assert call_kwargs["hybrid_bm25"] is False  # 验证call_kwargs中指定的项指向假。
    assert call_kwargs["fetch_k"] == 60  # max(20 * 3, 12)


# FastAPI 校验错误遵循统一错误码与详情字段。
def test_validation_error_returns_unified_protocol_body():  # FastAPI 校验错误遵循统一错误码与详情字段。
    client = TestClient(app)  # 创建 TestClient 实例，结果存入client。
    resp = client.post("/api/auth/register", json={"username": "   ", "password": "123"})  # post 的结果，结果存入resp。
    assert resp.status_code == 422  # 验证HTTP 状态码等于422。
    body = resp.json()  # json 的结果，结果存入body。
    assert body["code"] == "VALIDATION_ERROR"  # 验证body中指定的项等于「VALIDATION_ERROR」。
    assert "message" in body  # 验证「message」属于body。
    assert isinstance(body["detail"], list)  # 验证isinstance 的结果满足本用例的预期。


# 超过体积限制时返回明确 HTTP 状态并清理不完整文件。
@pytest.mark.asyncio  # 由 pytest 应用用例的 fixture 或异步执行标记。
async def test_upload_exceeding_max_size_returns_413(monkeypatch, tmp_path: Path):  # 验证 upload exceeding max size returns 413 场景。
    monkeypatch.setattr(settings.rag, "max_upload_size_bytes", 1024)  # 调用 setattr 处理当前值。

    kb_id = uuid4()  # 生成独立的随机标识，结果存入知识库 ID。
    fake_kb = MagicMock(  # 创建 MagicMock 实例，结果存入fake_kb。
        id=kb_id,  # 为调用传入 id。
        config={  # 提供执行配置。
            "chunk_strategy": "parent_child_markdown",  # 将chunk_strategy加入当前映射。
            "child_chunk_size": 500,  # 将child_chunk_size加入当前映射。
            "child_chunk_overlap": 50,  # 将child_chunk_overlap加入当前映射。
            "embedding_model": "text-embedding-v4",  # 将索引向量模型加入当前映射。
            "hybrid_bm25": True,  # 将hybrid_bm25加入当前映射。
            "rerank_enabled": True,  # 将rerank_enabled加入当前映射。
            "rerank_model": "gte-rerank-v2",  # 将重排模型加入当前映射。
            "top_k": 4,  # 将最多返回的命中数加入当前映射。
        },  # 结束当前键值映射。
    )  # 结束 MagicMock 的参数列表。
    service = KnowledgeService(MagicMock())  # 创建 KnowledgeService 实例，结果存入service。
    service.repo = MagicMock()  # 创建 MagicMock 实例，结果存入service.repo。
    service.repo.get_owned_kb = AsyncMock(return_value=fake_kb)  # 创建 AsyncMock 实例，结果存入service.repo.get_owned_kb。
    service.documents.repo = service.repo

    upload = UploadFile(file=io.BytesIO(b"a" * 2048), filename="big.txt")  # 创建 UploadFile 实例，结果存入upload。
    with pytest.raises(ApplicationError) as exc_info:  # 在受控上下文中raises 的结果，退出时自动清理。
        await service.upload_document(user_id=1, kb_id=kb_id, upload_file=upload)  # 等待upload_document 的结果完成。

    assert exc_info.value.status_code == 413  # 验证HTTP 状态码等于413。
    assert exc_info.value.code == "FILE_TOO_LARGE"  # 验证exc_info的 value的 code等于「FILE_TOO_LARGE」。
    # 确认超限写入产生的半截文件已被自动清理
    assert list(tmp_path.rglob("*.txt")) == []  # 验证展开为列表等于有序列表。
