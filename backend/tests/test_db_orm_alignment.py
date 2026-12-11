from pathlib import Path
import re
from unittest.mock import AsyncMock
from uuid import uuid4

import pytest
from sqlalchemy.dialects import postgresql

from app.modules.auth.models import LoginSession, Permission, RefreshCredential, Role, RolePermission, User, UserRole
from app.modules.console.models import SystemAnnouncement, SystemDailyMetric, SystemMailAccount, SystemSetting
from app.modules.conversations.models import ChatThread
from app.modules.knowledge.chunk_models import KnowledgeParentChunk
from app.modules.knowledge.models import IngestionJob, KnowledgeBase, KnowledgeDocument, KnowledgeUserSettings
from app.modules.models.models import CatalogRevision, ModelEntry, ModelPlatform, RoleBinding
from app.modules.models.repository import ModelCatalogRepository
from app.modules.runs.repository import RunAttempt
from app.modules.voice.references import clear_local_voice_profiles, voice_profile_models
from app.modules.voice.repository import VoiceProfile

ALL_ORM_MODELS = (
    User,
    Role,
    Permission,
    RolePermission,
    UserRole,
    LoginSession,
    RefreshCredential,
    VoiceProfile,
    ChatThread,
    RunAttempt,
    ModelPlatform,
    ModelEntry,
    RoleBinding,
    CatalogRevision,
    KnowledgeBase,
    KnowledgeDocument,
    IngestionJob,
    KnowledgeParentChunk,
    KnowledgeUserSettings,
    SystemSetting,
    SystemAnnouncement,
    SystemMailAccount,
    SystemDailyMetric,
)


def test_logical_foreign_key_standard_enforced_across_sql_and_orm():
    """全库强制执行逻辑外键规范：SQL 初始化脚本与全部 ORM 模型均不得声明物理外键约束。"""
    for model in ALL_ORM_MODELS:
        assert len(model.__table__.foreign_key_constraints) == 0, (
            f"{model.__tablename__} 不应声明物理外键约束"
        )

    assert KnowledgeBase.__table__.c.rerank_model.computed is not None
    assert KnowledgeBase.__table__.c.rerank_model.computed.persisted is True

    root = Path(__file__).resolve().parents[2]
    sql = (root / "deploy/postgres/init/01-schema.sql").read_text(encoding="utf-8")
    # 剥离 SQL 单行注释后再检查，防止注释中提及外键字样误报
    sql_without_comments = "\n".join(line.split("--", 1)[0] for line in sql.splitlines())
    assert re.search(r"\bREFERENCES\b", sql_without_comments, re.IGNORECASE) is None
    assert re.search(r"\bFOREIGN\s+KEY\b", sql_without_comments, re.IGNORECASE) is None

    migration = root / "deploy/postgres/migrations/001_drop_physical_foreign_keys.sql"
    assert migration.is_file()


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
    root = Path(__file__).resolve().parents[2]
    sql = (root / "deploy/postgres/init/01-schema.sql").read_text(encoding="utf-8")
    checkpoint_sql = (root / "deploy/postgres/init/02-checkpoint.sql").read_text(encoding="utf-8")
    migration_006 = (root / "deploy/postgres/migrations/006_perf_indexes.sql").read_text(encoding="utf-8")

    for expected in (
        "ON model_catalog.role_bindings (user_id, model_id)",
        "ON knowledge.bases (user_id, embedding_model)",
        "ON knowledge.bases (user_id, rerank_model)",
        "ON knowledge.ingestion_jobs (user_id, embedding_model, id DESC)",
        "ON identity.sessions (expires_at)",
        "ix_sessions_owner_active_expires",
        "ix_sessions_revoked_at",
        "ix_refresh_tokens_used_at",
        "ix_run_attempts_running_created",
        "ix_run_attempts_finished_at",
        "ix_run_attempts_created_status",
        "ix_documents_owner_kb_ready",
        "ix_ingestion_jobs_doc_succeeded",
        "ix_ingestion_jobs_finished_at",
        "ix_models_owner_kind_id",
        "ix_models_owner_upstream_lower",
        "ix_users_created_at",
    ):
        assert expected in sql, f"01-schema.sql 缺少索引: {expected}"

    for expected_idx in (
        "ix_sessions_owner_active_expires",
        "ix_sessions_revoked_at",
        "ix_refresh_tokens_used_at",
        "ix_run_attempts_running_created",
        "ix_run_attempts_finished_at",
        "ix_run_attempts_created_status",
        "ix_documents_owner_kb_ready",
        "ix_ingestion_jobs_doc_succeeded",
        "ix_ingestion_jobs_finished_at",
        "ix_models_owner_kind_id",
        "ix_models_owner_upstream_lower",
        "ix_users_created_at",
    ):
        assert expected_idx in migration_006, f"006_perf_indexes.sql 缺少索引: {expected_idx}"

    # 冗余索引已从基线移除
    assert "ix_threads_owner_activity" not in sql
    assert "checkpoints_thread_id_idx" not in checkpoint_sql
    assert "checkpoint_blobs_thread_id_idx" not in checkpoint_sql
    assert "checkpoint_writes_thread_id_idx" not in checkpoint_sql
