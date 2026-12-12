# 控制台用户数据访问子仓储：用户查询、资料与状态修改、在线会话撤销及逻辑外键级联删号。

from datetime import datetime, timezone
from uuid import UUID

from sqlalchemy import delete, func, select, text, update
from sqlalchemy.ext.asyncio import AsyncSession

from app.core.config import settings
from app.core.logging import get_logger
from app.core.security import decrypt_password
from app.infra.milvus import collection_name_for_model, delete_vectors_for_collection
from app.infra.mq import ROUTING_RESOURCE_CLEANUP_REQUESTED, enqueue_outbox_event
from app.infra.object_storage import get_object_storage, is_minio_uri, make_checkpoint_prefix
from app.infra.redis import cache_delete, cache_sessions_revoked, rbac_user_roles_key
from app.modules.auth.models import LoginSession, User, UserRole
from app.modules.auth.sessions import REVOCATION_CHANNEL

from .schemas import ConsoleUserItem, UserStatus

logger = get_logger(__name__)


def pick_primary_role(role_codes: list[str]) -> str:
    """将用户角色列表归一为单一主角色（兼容历史多角色记录：优先 admin，其次非 user）。"""
    if "admin" in role_codes:
        return "admin"
    for code in role_codes:
        if code != "user":
            return code
    return role_codes[0] if role_codes else "user"


class ConsoleUsersRepository:
    session: AsyncSession

    async def get_user(self, user_id: int) -> User | None:
        return await self.session.get(User, user_id)

    async def get_user_by_username(self, username: str) -> User | None:
        return await self.session.scalar(select(User).where(User.username == username))

    async def get_user_by_email(self, email: str) -> User | None:
        return await self.session.scalar(select(User).where(User.email == email))

    async def list_users(self) -> list[ConsoleUserItem]:
        users = list((await self.session.scalars(select(User).order_by(User.id.asc()))).all())
        if not users:
            return []

        user_ids = [u.id for u in users]
        role_rows = (
            await self.session.execute(
                select(UserRole.user_id, UserRole.role_code)
                .where(UserRole.user_id.in_(user_ids))
                .order_by(UserRole.role_code.asc())
            )
        ).all()
        roles_by_user: dict[int, list[str]] = {}
        for uid, role_code in role_rows:
            roles_by_user.setdefault(uid, []).append(role_code)

        session_rows = (
            await self.session.execute(
                select(LoginSession.user_id, func.count(LoginSession.id))
                .where(
                    LoginSession.user_id.in_(user_ids),
                    LoginSession.revoked_at.is_(None),
                    LoginSession.expires_at > func.now(),
                )
                .group_by(LoginSession.user_id)
            )
        ).all()
        sessions_by_user = {uid: int(count) for uid, count in session_rows}

        items: list[ConsoleUserItem] = []
        for u in users:
            primary = pick_primary_role(roles_by_user.get(u.id, []))
            items.append(
                ConsoleUserItem(
                    id=u.id,
                    username=u.username,
                    email=u.email,
                    password=decrypt_password(u.password_hash),
                    status="disabled" if u.status == "disabled" else "active",
                    role=primary,
                    roles=[primary],
                    active_sessions=sessions_by_user.get(u.id, 0),
                    created_at=u.created_at,
                )
            )
        return items

    async def get_user_item(self, user_id: int) -> ConsoleUserItem | None:
        user = await self.get_user(user_id)
        if user is None:
            return None
        roles = list(
            (
                await self.session.scalars(
                    select(UserRole.role_code)
                    .where(UserRole.user_id == user_id)
                    .order_by(UserRole.role_code.asc())
                )
            ).all()
        )
        primary = pick_primary_role(roles)
        active_sessions = int(
            await self.session.scalar(
                select(func.count(LoginSession.id)).where(
                    LoginSession.user_id == user_id,
                    LoginSession.revoked_at.is_(None),
                    LoginSession.expires_at > func.now(),
                )
            )
            or 0
        )
        return ConsoleUserItem(
            id=user.id,
            username=user.username,
            email=user.email,
            password=decrypt_password(user.password_hash),
            status="disabled" if user.status == "disabled" else "active",
            role=primary,
            roles=[primary],
            active_sessions=active_sessions,
            created_at=user.created_at,
        )

    async def _revoke_active_sessions_in_tx(self, user_id: int) -> list[UUID]:
        now = datetime.now(timezone.utc)
        # 单条 UPDATE ... RETURNING 批量撤销活跃会话，再单次 unnest 广播 pg_notify，消除 N+1 往返。
        revoked_ids = list(
            (
                await self.session.scalars(
                    update(LoginSession)
                    .where(
                        LoginSession.user_id == user_id,
                        LoginSession.revoked_at.is_(None),
                        LoginSession.expires_at > func.now(),
                    )
                    .values(revoked_at=now)
                    .returning(LoginSession.id)
                )
            ).all()
        )
        if revoked_ids:
            await self.session.execute(
                text("SELECT pg_notify(:channel, sid) FROM unnest(CAST(:sids AS text[])) AS sid"),
                {"channel": REVOCATION_CHANNEL, "sids": [str(sid) for sid in revoked_ids]},
            )
        return revoked_ids

    async def update_user(
        self,
        user: User,
        *,
        username: str,
        email: str,
        status: UserStatus,
        role_code: str,
        password_hash: str | None = None,
        revoke_sessions: bool = False,
    ) -> int:
        user.username = username
        user.email = email
        user.status = status
        if password_hash is not None:
            user.password_hash = password_hash
        user.updated_at = datetime.now(timezone.utc)
        await self.session.execute(delete(UserRole).where(UserRole.user_id == user.id))
        self.session.add(UserRole(user_id=user.id, role_code=role_code))
        should_revoke = status == "disabled" or revoke_sessions
        revoked_ids = await self._revoke_active_sessions_in_tx(user.id) if should_revoke else []
        await self.session.commit()
        await cache_delete(rbac_user_roles_key(user.id))
        await cache_sessions_revoked(revoked_ids)
        return len(revoked_ids)

    async def set_user_status(self, user: User, status: UserStatus) -> int:
        user.status = status
        user.updated_at = datetime.now(timezone.utc)
        revoked_ids = await self._revoke_active_sessions_in_tx(user.id) if status == "disabled" else []
        await self.session.commit()
        await cache_sessions_revoked(revoked_ids)
        return len(revoked_ids)

    async def revoke_user_sessions(self, user_id: int) -> int:
        revoked_ids = await self._revoke_active_sessions_in_tx(user_id)
        await self.session.commit()
        await cache_sessions_revoked(revoked_ids)
        return len(revoked_ids)

    async def delete_user(self, user: User) -> int:
        """遵循逻辑外键规范：在同一事务内显式撤销会话、清理全部关联子表与 LangGraph 检查点，
        开启 RabbitMQ 时同事务写入 resource.cleanup.requested Outbox 异步清理，否则提交后同步回退清理。"""
        user_id = user.id
        params = {"uid": user_id}

        # 事务提交前先快照待清理的外部资产标识（线程检查点、文档与音色 MinIO 对象、Milvus 向量代际）
        thread_ids = [
            str(row[0])
            for row in (
                await self.session.execute(
                    text("SELECT id::text FROM conversation.threads WHERE user_id = :uid"), params,
                )
            ).all()
        ]
        doc_rows = (
            await self.session.execute(
                text("SELECT id, storage_path FROM knowledge.documents WHERE user_id = :uid"), params,
            )
        ).all()
        kb_ids = [
            str(row[0])
            for row in (
                await self.session.execute(
                    text("SELECT id::text FROM knowledge.bases WHERE user_id = :uid"), params,
                )
            ).all()
        ]
        voice_uris = [
            str(row[0])
            for row in (
                await self.session.execute(
                    text("SELECT upstream_voice_id FROM identity.voice_profiles WHERE user_id = :uid"), params,
                )
            ).all()
            if isinstance(row[0], str) and is_minio_uri(row[0])
        ]
        vector_generations = [
            (str(row[0]), str(row[1]))
            for row in (
                await self.session.execute(
                    text(
                        "SELECT DISTINCT embedding_model, catalog_id::text "
                        "FROM knowledge.ingestion_jobs "
                        "WHERE user_id = :uid AND catalog_id IS NOT NULL"
                    ),
                    params,
                )
            ).all()
            if row[0] and row[1]
        ]

        revoked_ids = await self._revoke_active_sessions_in_tx(user_id)
        cleanup_statements = (
            "DELETE FROM identity.refresh_tokens WHERE session_id IN (SELECT id FROM identity.sessions WHERE user_id = :uid)",
            "DELETE FROM identity.sessions WHERE user_id = :uid",
            "DELETE FROM identity.user_roles WHERE user_id = :uid",
            "DELETE FROM identity.voice_profiles WHERE user_id = :uid",
            "DELETE FROM conversation.run_attempts WHERE user_id = :uid",
            "DELETE FROM conversation.threads WHERE user_id = :uid",
            "DELETE FROM knowledge.parent_chunks WHERE doc_id IN (SELECT id FROM knowledge.documents WHERE user_id = :uid)",
            "DELETE FROM knowledge.ingestion_jobs WHERE user_id = :uid",
            "DELETE FROM knowledge.documents WHERE user_id = :uid",
            "DELETE FROM knowledge.bases WHERE user_id = :uid",
            "DELETE FROM knowledge.user_settings WHERE user_id = :uid",
            "DELETE FROM model_catalog.role_bindings WHERE user_id = :uid",
            "DELETE FROM model_catalog.models WHERE user_id = :uid",
            "DELETE FROM model_catalog.platforms WHERE user_id = :uid",
            "DELETE FROM model_catalog.revision WHERE user_id = :uid",
            "UPDATE system.settings SET updated_by = NULL WHERE updated_by = :uid",
            "UPDATE system.announcements SET created_by = NULL WHERE created_by = :uid",
        )
        for sql in cleanup_statements:
            await self.session.execute(text(sql), params)
        if thread_ids:
            for cp_table in ("checkpoint.checkpoint_writes", "checkpoint.checkpoint_blobs", "checkpoint.checkpoints"):
                await self.session.execute(
                    text(f"DELETE FROM {cp_table} WHERE thread_id = ANY(:tids)"),
                    {"tids": thread_ids},
                )
        await self.session.delete(user)

        use_mq_cleanup = bool(settings.rabbitmq.enabled)
        if use_mq_cleanup:
            minio_uris: list[str] = []
            seen_uris: set[str] = set()
            for _, storage_path in doc_rows:
                if isinstance(storage_path, str) and is_minio_uri(storage_path) and storage_path not in seen_uris:
                    seen_uris.add(storage_path)
                    minio_uris.append(storage_path)
            for uri in voice_uris:
                if uri not in seen_uris:
                    seen_uris.add(uri)
                    minio_uris.append(uri)

            minio_prefixes: list[str] = [
                *(f"{user_id}/{kid}/" for kid in kb_ids),
                *(make_checkpoint_prefix(doc_id) for doc_id, _ in doc_rows),  # type: ignore[arg-type]
            ]
            milvus_targets: list[dict[str, object]] = [
                {"kb_id": kid, "vector_generation": None} for kid in kb_ids
            ]
            milvus_collections: list[str] = []
            seen_cols: set[str] = set()
            for model_name, catalog_id in vector_generations:
                col = collection_name_for_model(model_name, catalog_id)
                if col not in seen_cols:
                    seen_cols.add(col)
                    milvus_collections.append(col)
            milvus_expr = (
                "kb_id in [" + ", ".join(f'"{kid}"' for kid in kb_ids) + "]"
                if kb_ids
                else ""
            )

            if minio_uris or minio_prefixes or milvus_targets or milvus_collections:
                await enqueue_outbox_event(
                    self.session,
                    event_key=f"resource.cleanup:user:{user_id}",
                    routing_key=ROUTING_RESOURCE_CLEANUP_REQUESTED,
                    payload={
                        "resource": "user",
                        "user_id": user_id,
                        "kb_ids": kb_ids,
                        "doc_ids": [str(doc_id) for doc_id, _ in doc_rows],
                        "minio_uris": minio_uris,
                        "minio_prefixes": minio_prefixes,
                        "milvus_targets": milvus_targets,
                        "milvus_collections": milvus_collections,
                        "milvus_expr": milvus_expr,
                    },
                )

        await self.session.commit()
        await cache_delete(rbac_user_roles_key(user_id))
        await cache_sessions_revoked(revoked_ids)

        if not use_mq_cleanup:
            # 未开启 RabbitMQ 时：事务提交后同步回退清理外部 MinIO 对象与 Milvus 向量
            await self._cleanup_external_user_assets(
                user_id=user_id,
                doc_rows=doc_rows,
                voice_uris=voice_uris,
                kb_ids=kb_ids,
                vector_generations=vector_generations,
            )
        return len(revoked_ids)

    @staticmethod
    async def _cleanup_external_user_assets(
        *,
        user_id: int,
        doc_rows: list[tuple[object, object]],
        voice_uris: list[str],
        kb_ids: list[str],
        vector_generations: list[tuple[str, str]],
    ) -> None:
        storage = get_object_storage()
        for doc_id, storage_path in doc_rows:
            try:
                if isinstance(storage_path, str) and is_minio_uri(storage_path):
                    await storage.delete_object(storage_path)
                await storage.delete_prefix(make_checkpoint_prefix(doc_id))  # type: ignore[arg-type]
            except Exception:  # noqa: BLE001
                logger.warning("删号后清理文档 MinIO 资产失败（交由 GC 兜底）", user_id=user_id, doc_id=str(doc_id))
        for uri in voice_uris:
            try:
                await storage.delete_object(uri)
            except Exception:  # noqa: BLE001
                logger.warning("删号后清理音色 MinIO 资产失败（交由 GC 兜底）", user_id=user_id)
        if kb_ids and vector_generations:
            expr = "kb_id in [" + ", ".join(f'"{kid}"' for kid in kb_ids) + "]"
            seen_cols: set[str] = set()
            for model_name, catalog_id in vector_generations:
                col = collection_name_for_model(model_name, catalog_id)
                if col in seen_cols:
                    continue
                seen_cols.add(col)
                try:
                    await delete_vectors_for_collection(col, expr)
                except Exception:  # noqa: BLE001
                    logger.warning("删号后清理 Milvus 向量失败", user_id=user_id, collection=col)
