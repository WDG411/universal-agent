# 验证两项核心能力：1）无模型建库不读取目录也不自动填任何模型；2）知识库原始文件走 MinIO 对象存储（含存量本地路径兼容与失败回滚）。

from datetime import UTC, datetime
import io
from pathlib import Path
import sys
from threading import Thread
from types import ModuleType, SimpleNamespace
from unittest.mock import AsyncMock
from uuid import uuid4

from fastapi import UploadFile
import pytest

if "mineru" not in sys.modules:
    _mineru_stub = ModuleType("mineru")
    _mineru_stub.MinerU = object  # type: ignore[attr-defined]
    _mineru_stub.PageLimitError = type("PageLimitError", (Exception,), {})  # type: ignore[attr-defined]
    sys.modules["mineru"] = _mineru_stub

from app.infra.object_storage import (
    MinioDocumentStore,
    build_minio_uri,
    checkpoint_anchor_for_document,
    is_minio_uri,
    make_knowledge_object_key,
    parse_minio_uri,
)
from app.modules.knowledge import document_service, service
from app.modules.knowledge.schemas import CreateKnowledgeBaseRequest


class _FakeMinioError(Exception):
    def __init__(self, code: str) -> None:
        super().__init__(code)
        self.code = code


class _FakeMinioClient:
    def __init__(self) -> None:
        self.buckets: set[str] = set()
        self.objects: dict[tuple[str, str], bytes] = {}

    def bucket_exists(self, bucket: str) -> bool:
        return bucket in self.buckets

    def make_bucket(self, bucket: str) -> None:
        self.buckets.add(bucket)

    def fput_object(self, bucket: str, key: str, file_path: str, content_type: str = "") -> None:
        assert bucket in self.buckets
        self.objects[(bucket, key)] = Path(file_path).read_bytes()

    def stat_object(self, bucket: str, key: str) -> dict:
        if (bucket, key) not in self.objects:
            raise _FakeMinioError("NoSuchKey")
        return {"size": len(self.objects[(bucket, key)])}

    def fget_object(self, bucket: str, key: str, dest_path: str) -> None:
        if (bucket, key) not in self.objects:
            raise _FakeMinioError("NoSuchKey")
        Path(dest_path).write_bytes(self.objects[(bucket, key)])

    def remove_object(self, bucket: str, key: str) -> None:
        self.objects.pop((bucket, key), None)

    def list_objects(self, bucket: str, prefix: str = "", recursive: bool = True):
        return [
            SimpleNamespace(object_name=key)
            for (b, key) in list(self.objects)
            if b == bucket and key.startswith(prefix)
        ]


def test_first_put_initializes_lazy_client_without_waiting_on_its_bucket_lock(monkeypatch, tmp_path):
    client = _FakeMinioClient()
    module = ModuleType("minio")
    module.Minio = lambda *args, **kwargs: client
    monkeypatch.setitem(sys.modules, "minio", module)
    store = MinioDocumentStore()
    source = tmp_path / "first.txt"
    source.write_bytes(b"first object")

    upload = Thread(
        target=store._put_file_sync,
        args=("first-bucket", "first.txt", source, "text/plain"),
        daemon=True,
    )
    upload.start()
    upload.join(timeout=2)

    assert not upload.is_alive()
    assert client.objects[("first-bucket", "first.txt")] == b"first object"


@pytest.mark.asyncio
async def test_create_knowledge_base_is_pure_container_without_touching_model_catalog(monkeypatch):
    monkeypatch.setattr(
        service,
        "get_user_catalog",
        AsyncMock(side_effect=AssertionError("建库不应读取模型目录")),
    )
    created_args = {}

    async def fake_create_kb(*, user_id, name, description, config, embedding_model):
        created_args.update(
            user_id=user_id, name=name, description=description, config=config, embedding_model=embedding_model,
        )
        return SimpleNamespace(
            id=uuid4(),
            name=name,
            description=description,
            updated_at=datetime.now(UTC),
            embedding_model=embedding_model,
            config=config,
        )

    repo = SimpleNamespace(create_kb=AsyncMock(side_effect=fake_create_kb))
    svc = service.KnowledgeService(session=SimpleNamespace())
    svc.repo = repo

    item = await svc.create_knowledge_base(7, CreateKnowledgeBaseRequest(name="产品文档", description="测试"))
    assert created_args["embedding_model"] == ""
    assert created_args["config"]["rerank_model"] == ""
    assert created_args["config"]["rerank_enabled"] is False
    assert item.config.embedding_model == ""
    assert item.config.rerank_model == ""
    assert item.config.rerank_enabled is False


@pytest.mark.asyncio
async def test_minio_document_store_roundtrip_prefix_cleanup_and_legacy_local_compat(tmp_path):
    fake_client = _FakeMinioClient()
    store = MinioDocumentStore(client=fake_client)

    src = tmp_path / "sample.md"
    src.write_text("# 标题\n正文内容", encoding="utf-8")

    kb_id, doc_id = uuid4(), uuid4()
    key = make_knowledge_object_key(3, kb_id, doc_id, ".md")
    uri = await store.put_file(key, src, bucket="knowledge-documents")
    assert uri == build_minio_uri("knowledge-documents", key)
    assert is_minio_uri(uri)
    assert parse_minio_uri(uri) == ("knowledge-documents", key)
    assert await store.exists(uri) is True

    async with store.open_local_copy(uri) as downloaded:
        assert downloaded.suffix == ".md"
        assert downloaded.read_text(encoding="utf-8") == "# 标题\n正文内容"
        downloaded_path = downloaded
    assert not downloaded_path.exists()

    anchor = checkpoint_anchor_for_document(doc_id, uri)
    assert anchor.parent.name == "checkpoints"

    # 兼容存量本地文件路径
    assert await store.exists(str(src)) is True
    async with store.open_local_copy(str(src)) as legacy:
        assert legacy == src
    assert checkpoint_anchor_for_document(doc_id, str(src)) == src

    await store.delete_prefix(f"3/{kb_id}/", bucket="knowledge-documents")
    assert await store.exists(uri) is False


@pytest.mark.asyncio
async def test_upload_document_stores_object_in_minio_and_rolls_back_on_db_error(monkeypatch):
    fake_client = _FakeMinioClient()
    store = MinioDocumentStore(client=fake_client)
    monkeypatch.setattr(document_service, "get_document_store", lambda: store)

    kb_id = uuid4()
    saved_docs = []

    async def fake_create_document(doc):
        doc.parent_chunks = 0
        doc.child_chunks = 0
        doc.created_at = datetime.now(UTC)
        saved_docs.append(doc)
        return doc

    repo = SimpleNamespace(
        get_owned_kb=AsyncMock(return_value=SimpleNamespace(id=kb_id)),
        create_document=AsyncMock(side_effect=fake_create_document),
    )
    svc = document_service.KnowledgeDocumentService(repo, resolve_mineru_token=AsyncMock(return_value=""))

    upload = UploadFile(filename="guide.md", file=io.BytesIO(b"# hello\nworld"))
    item = await svc.upload_document(user_id=9, kb_id=kb_id, upload_file=upload)
    assert item.name == "guide.md"
    assert len(saved_docs) == 1
    assert is_minio_uri(saved_docs[0].storage_path)
    assert await store.exists(saved_docs[0].storage_path) is True

    # 数据库写入失败时必须回滚删除已上传的 MinIO 对象
    repo_fail = SimpleNamespace(
        get_owned_kb=AsyncMock(return_value=SimpleNamespace(id=kb_id)),
        create_document=AsyncMock(side_effect=RuntimeError("db down")),
    )
    svc_fail = document_service.KnowledgeDocumentService(repo_fail, resolve_mineru_token=AsyncMock(return_value=""))
    before_count = len(fake_client.objects)
    with pytest.raises(RuntimeError, match="db down"):
        await svc_fail.upload_document(
            user_id=9, kb_id=kb_id, upload_file=UploadFile(filename="fail.md", file=io.BytesIO(b"abc")),
        )
    assert len(fake_client.objects) == before_count


def test_parse_checkpoint_persists_to_minio_without_local_files(tmp_path):
    """MinIO 文档的解析断点全程读写 MinIO，不在本地磁盘创建任何文件。"""
    import io
    from types import SimpleNamespace
    from app.infra.object_storage import ObjectStorage
    from app.modules.knowledge.ingestion.parse_checkpoint import ParseCheckpoint

    class _MinioTextClient(_FakeMinioClient):
        def get_object(self, bucket, key):
            if (bucket, key) not in self.objects:
                raise _FakeMinioError("NoSuchKey")
            return io.BytesIO(self.objects[(bucket, key)])

        def list_objects(self, bucket, prefix="", recursive=True):
            return [
                SimpleNamespace(object_name=k)
                for (b, k) in self.objects
                if b == bucket and k.startswith(prefix)
            ]

    fake = _MinioTextClient()
    storage = ObjectStorage(client=fake)
    doc_id = uuid4()
    uri = build_minio_uri("knowledge-documents", f"1/{uuid4()}/{doc_id}.pdf")

    cp = ParseCheckpoint.for_document(doc_id, uri, storage=storage)
    assert cp.path is None
    cp.set_total_pages(10)
    cp.save_batch(0, 5, "# 第一部分")
    cp.save_raw_markdown("# 原始")
    cp.save_markdown("# 终稿")

    assert cp.progress() == (5, 10)
    assert cp.batch_texts() == [(0, 5, "# 第一部分")]
    assert cp.load_raw_markdown() == "# 原始"
    assert cp.load_markdown() == "# 终稿"
    assert list(tmp_path.iterdir()) == []

    cp.clear()
    assert cp.progress() == (None, None)
    assert cp.load_markdown() is None
