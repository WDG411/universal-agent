from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock
from uuid import uuid4

import pytest

from app.core.config import settings
from app.core.exceptions import ApplicationError
from app.infra.llm import ModelNotFoundError
from app.modules.knowledge import service as kb_service
from app.modules.models.credentials import decrypt_key, encrypt_key


def test_credentials_require_independent_secret_and_survive_jwt_rotation(monkeypatch):
    monkeypatch.setattr(settings.model_credentials, "secret", "")
    with pytest.raises(ApplicationError) as exc:
        encrypt_key("sk-test-secret")
    assert exc.value.status_code == 500
    assert exc.value.code == "MODEL_KEY_SECRET_UNCONFIGURED"

    monkeypatch.setattr(settings.model_credentials, "secret", "independent-encryption-key-v1")
    monkeypatch.setattr(settings.jwt, "secret_key", "jwt-key-before-rotation")
    ciphertext = encrypt_key("sk-live-bailian-key")

    # Rotating JWT_SECRET_KEY must not break decryption of saved model API keys.
    monkeypatch.setattr(settings.jwt, "secret_key", "jwt-key-after-rotation")
    assert decrypt_key(ciphertext) == "sk-live-bailian-key"


@pytest.mark.asyncio
async def test_delete_knowledge_base_deletes_milvus_before_pg_and_aborts_on_milvus_failure(monkeypatch):
    kb_id = uuid4()
    kb = SimpleNamespace(id=kb_id, user_id=1, embedding_model="emb-1")
    ready_doc = SimpleNamespace(id=uuid4(), status="ready")
    order: list[str] = []

    class FakeRepo:
        async def get_owned_kb(self, user_id, target_kb_id, *, lock=False):
            return kb

        async def list_docs_by_kb(self, target_kb_id):
            return [ready_doc]

        async def delete_kb(self, target):
            order.append("pg_delete_kb")

    class FakeStore:
        async def delete_by_expr(self, expr: str):
            assert expr == f'kb_id == "{kb_id}"'
            order.append("milvus_delete_kb")

    monkeypatch.setattr(kb_service, "get_user_catalog", AsyncMock(return_value=object()))
    monkeypatch.setattr(kb_service, "get_embedding_store", AsyncMock(return_value=FakeStore()))

    svc = kb_service.KnowledgeService.__new__(kb_service.KnowledgeService)
    svc.repo = FakeRepo()  # type: ignore[assignment]
    await svc.delete_knowledge_base(1, SimpleNamespace(kb_id=kb_id))
    assert order == ["milvus_delete_kb", "pg_delete_kb"]

    # If Milvus fails, PG delete MUST NOT run.
    order.clear()
    failing_store = SimpleNamespace(delete_by_expr=AsyncMock(side_effect=RuntimeError("milvus offline")))
    monkeypatch.setattr(kb_service, "get_embedding_store", AsyncMock(return_value=failing_store))
    with pytest.raises(ApplicationError) as exc:
        await svc.delete_knowledge_base(1, SimpleNamespace(kb_id=kb_id))
    assert exc.value.status_code == 503
    assert exc.value.code == "VECTOR_STORE_UNAVAILABLE"
    assert order == []


@pytest.mark.asyncio
async def test_delete_document_deletes_milvus_before_pg_and_allows_missing_model(monkeypatch, tmp_path: Path):
    doc_id = uuid4()
    file_path = tmp_path / "sample.txt"
    file_path.write_text("hello", encoding="utf-8")
    doc = SimpleNamespace(id=doc_id, status="ready", storage_path=str(file_path))
    job = SimpleNamespace(embedding_model="emb-1")
    order: list[str] = []

    class FakeRepo:
        async def get_owned_doc(self, user_id, target_doc_id, *, lock=False):
            return doc

        async def latest_job(self, target_doc_id):
            return job

        async def delete_document(self, target):
            order.append("pg_delete_doc")

    # Milvus outage aborts before PG delete.
    failing_store = SimpleNamespace(delete_by_expr=AsyncMock(side_effect=RuntimeError("milvus down")))
    monkeypatch.setattr(kb_service, "get_user_catalog", AsyncMock(return_value=object()))
    monkeypatch.setattr(kb_service, "get_embedding_store", AsyncMock(return_value=failing_store))

    svc = kb_service.KnowledgeService.__new__(kb_service.KnowledgeService)
    svc.repo = FakeRepo()  # type: ignore[assignment]
    with pytest.raises(ApplicationError) as exc:
        await svc.delete_document(1, SimpleNamespace(doc_id=doc_id))
    assert exc.value.code == "VECTOR_STORE_UNAVAILABLE"
    assert order == []
    assert file_path.exists()

    # If embedding model is no longer in catalog, allow PG + file cleanup.
    monkeypatch.setattr(kb_service, "get_embedding_store", AsyncMock(side_effect=ModelNotFoundError("gone")))
    await svc.delete_document(1, SimpleNamespace(doc_id=doc_id))
    assert order == ["pg_delete_doc"]
    assert not file_path.exists()
