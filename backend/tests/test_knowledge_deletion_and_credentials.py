from types import SimpleNamespace
from unittest.mock import AsyncMock
from uuid import uuid4

import pytest

from app.core.config import settings
from app.core.crypto import decrypt_key, encrypt_key
from app.core.exceptions import ApplicationError
from app.infra.llm import ModelNotFoundError
from app.modules.knowledge import document_service, service as kb_service, vector_cleanup


def test_credentials_require_app_secret_and_use_single_key(monkeypatch):
    monkeypatch.setattr(settings.jwt, "secret_key", "")
    with pytest.raises(ApplicationError) as exc:
        encrypt_key("sk-test-secret")
    assert exc.value.status_code == 500
    assert exc.value.code == "APP_SECRET_UNCONFIGURED"

    monkeypatch.setattr(settings.jwt, "secret_key", "unified-app-secret-key-v1-32bytes")
    ciphertext = encrypt_key("sk-live-bailian-key")
    assert decrypt_key(ciphertext) == "sk-live-bailian-key"

    monkeypatch.setattr(settings.jwt, "secret_key", "another-app-secret-key-v2-32bytes")
    with pytest.raises(ApplicationError) as dec_exc:
        decrypt_key(ciphertext)
    assert dec_exc.value.code == "MODEL_KEY_DECRYPTION_FAILED"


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

        async def list_vector_generations_for_kb(self, target_kb_id):
            return []

        async def delete_kb(self, target):
            order.append("pg_delete_kb")

    class FakeStore:
        async def delete_by_expr(self, expr: str):
            assert expr == f'kb_id == "{kb_id}"'
            order.append("milvus_delete_kb")

    fake_catalog = SimpleNamespace(embedding_index_key=lambda model_name: "idx-1")
    fake_obj_storage = SimpleNamespace(
        delete_prefix=AsyncMock(),
        delete_object=AsyncMock(),
    )
    monkeypatch.setattr(vector_cleanup, "get_user_catalog", AsyncMock(return_value=fake_catalog))
    monkeypatch.setattr(vector_cleanup, "get_embedding_store", AsyncMock(return_value=FakeStore()))
    monkeypatch.setattr(kb_service, "get_object_storage", lambda: fake_obj_storage)

    svc = kb_service.KnowledgeService.__new__(kb_service.KnowledgeService)
    svc.repo = FakeRepo()  # type: ignore[assignment]
    await svc.delete_knowledge_base(1, SimpleNamespace(kb_id=kb_id))
    assert order == ["milvus_delete_kb", "pg_delete_kb"]

    # If Milvus fails, PG delete MUST NOT run.
    order.clear()
    failing_store = SimpleNamespace(delete_by_expr=AsyncMock(side_effect=RuntimeError("milvus offline")))
    monkeypatch.setattr(vector_cleanup, "get_embedding_store", AsyncMock(return_value=failing_store))
    with pytest.raises(ApplicationError) as exc:
        await svc.delete_knowledge_base(1, SimpleNamespace(kb_id=kb_id))
    assert exc.value.status_code == 503
    assert exc.value.code == "VECTOR_STORE_UNAVAILABLE"
    assert order == []


@pytest.mark.asyncio
async def test_delete_document_deletes_milvus_before_pg_and_allows_missing_model(monkeypatch):
    doc_id = uuid4()
    storage_uri = f"minio://knowledge-documents/1/kb/{doc_id}.txt"
    doc = SimpleNamespace(id=doc_id, status="ready", storage_path=storage_uri)
    job = SimpleNamespace(embedding_model="emb-1")
    order: list[str] = []

    class FakeRepo:
        async def get_owned_doc(self, user_id, target_doc_id, *, lock=False):
            return doc

        async def latest_job(self, target_doc_id):
            return job

        async def list_vector_generations_for_doc(self, target_doc_id):
            return []

        async def delete_document(self, target):
            order.append("pg_delete_doc")

    fake_catalog = SimpleNamespace(embedding_index_key=lambda model_name: "idx-1")
    fake_obj_storage = SimpleNamespace(
        delete_object=AsyncMock(),
        delete_prefix=AsyncMock(),
    )

    # Milvus outage aborts before PG delete.
    failing_store = SimpleNamespace(delete_by_expr=AsyncMock(side_effect=RuntimeError("milvus down")))
    monkeypatch.setattr(vector_cleanup, "get_user_catalog", AsyncMock(return_value=fake_catalog))
    monkeypatch.setattr(vector_cleanup, "get_embedding_store", AsyncMock(return_value=failing_store))
    monkeypatch.setattr(document_service, "get_object_storage", lambda: fake_obj_storage)

    svc = kb_service.KnowledgeService.__new__(kb_service.KnowledgeService)
    svc.repo = FakeRepo()  # type: ignore[assignment]
    svc.documents = document_service.KnowledgeDocumentService(
        svc.repo, resolve_mineru_token=AsyncMock(return_value=""),
    )
    with pytest.raises(ApplicationError) as exc:
        await svc.delete_document(1, SimpleNamespace(doc_id=doc_id))
    assert exc.value.code == "VECTOR_STORE_UNAVAILABLE"
    assert order == []
    fake_obj_storage.delete_object.assert_not_awaited()

    # If embedding model is no longer in catalog, allow PG + MinIO cleanup.
    monkeypatch.setattr(vector_cleanup, "get_embedding_store", AsyncMock(side_effect=ModelNotFoundError("gone")))
    await svc.delete_document(1, SimpleNamespace(doc_id=doc_id))
    assert order == ["pg_delete_doc"]
    fake_obj_storage.delete_object.assert_awaited_once_with(storage_uri)
