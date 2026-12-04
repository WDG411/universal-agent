-- 补充租户维度外键校验与过期会话清理所需的复合索引。
BEGIN;

CREATE INDEX IF NOT EXISTS ix_role_bindings_owner_model
    ON model_catalog.role_bindings (user_id, model_id);

CREATE INDEX IF NOT EXISTS ix_bases_owner_embedding_model
    ON knowledge.bases (user_id, embedding_model);

CREATE INDEX IF NOT EXISTS ix_bases_owner_rerank_model
    ON knowledge.bases (user_id, rerank_model);

CREATE INDEX IF NOT EXISTS ix_ingestion_jobs_owner_embedding_history
    ON knowledge.ingestion_jobs (user_id, embedding_model, id DESC);

CREATE INDEX IF NOT EXISTS ix_sessions_expires_at
    ON identity.sessions (expires_at);

COMMIT;
