from pathlib import Path
from unittest.mock import AsyncMock
from uuid import uuid4

import pytest
from sqlalchemy.dialects import postgresql

from app.modules.knowledge.models import IngestionJob, KnowledgeBase
from app.modules.models.repository import ModelCatalogRepository
from app.modules.voice.references import clear_local_voice_profiles, voice_profile_models
from app.modules.voice.repository import VoiceProfile


def _fk_targets(table) -> set[tuple[tuple[str, ...], tuple[str, ...]]]:
    result = set()
    for fk in table.foreign_key_constraints:
        local = tuple(fk.column_keys)
        remote = tuple(f"{el.column.table.fullname}.{el.column.name}" for el in fk.elements)
        result.add((local, remote))
    return result


def test_orm_composite_foreign_keys_and_computed_columns_match_sql():
    vp_fks = _fk_targets(VoiceProfile.__table__)
    assert (
        ("user_id", "model_id"),
        ("model_catalog.models.user_id", "model_catalog.models.id"),
    ) in vp_fks

    kb_fks = _fk_targets(KnowledgeBase.__table__)
    assert (
        ("user_id", "embedding_model"),
        ("model_catalog.models.user_id", "model_catalog.models.id"),
    ) in kb_fks
    assert (
        ("user_id", "rerank_model"),
        ("model_catalog.models.user_id", "model_catalog.models.id"),
    ) in kb_fks
    assert KnowledgeBase.__table__.c.rerank_model.computed is not None
    assert KnowledgeBase.__table__.c.rerank_model.computed.persisted is True

    job_fks = _fk_targets(IngestionJob.__table__)
    assert (
        ("doc_id", "user_id"),
        ("knowledge.documents.id", "knowledge.documents.user_id"),
    ) in job_fks
    assert (
        ("user_id", "embedding_model"),
        ("model_catalog.models.user_id", "model_catalog.models.id"),
    ) in job_fks


@pytest.mark.asyncio
async def test_repository_queries_use_generated_rerank_column_and_explicit_user_id():
    captured: list[str] = []

    class FakeSession:
        async def scalars(self, stmt):
            captured.append(str(stmt.compile(dialect=postgresql.dialect())))
            return []

        async def scalar(self, stmt):
            captured.append(str(stmt.compile(dialect=postgresql.dialect())))
            return 0

        async def execute(self, stmt):
            captured.append(str(stmt.compile(dialect=postgresql.dialect())))
            return AsyncMock()

    session = FakeSession()
    repo = ModelCatalogRepository(session)  # type: ignore[arg-type]

    await repo.referenced_knowledge_bases(["m1"], user_id=7)
    assert "knowledge.bases.rerank_model IN" in captured[-1]
    assert "config ->>" not in captured[-1]
    assert "knowledge.bases.user_id =" in captured[-1]

    await repo.platform_models(uuid4(), user_id=7)
    assert "model_catalog.models.user_id =" in captured[-1]

    await repo.delete_platform_models(uuid4(), user_id=7, model_ids={"m1"})
    assert "model_catalog.models.user_id =" in captured[-1]

    await voice_profile_models(session, 7, ["m1"])  # type: ignore[arg-type]
    assert "identity.voice_profiles.user_id =" in captured[-1]

    await clear_local_voice_profiles(session, 7, "m1")  # type: ignore[arg-type]
    assert "identity.voice_profiles.user_id =" in captured[-1]


def test_review_indexes_sql_declares_all_required_indexes():
    sql = (Path(__file__).resolve().parents[2] / "deploy/postgres/init/08-review-indexes.sql").read_text(encoding="utf-8")
    for expected in (
        "ON model_catalog.role_bindings (user_id, model_id)",
        "ON knowledge.bases (user_id, embedding_model)",
        "ON knowledge.bases (user_id, rerank_model)",
        "ON knowledge.ingestion_jobs (user_id, embedding_model, id DESC)",
        "ON identity.sessions (expires_at)",
    ):
        assert expected in sql
