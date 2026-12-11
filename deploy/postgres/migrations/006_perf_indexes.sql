-- 006: 清理冗余索引/历史遗留复合唯一约束，并补齐高频热路径的部分与复合索引。

-- 1. 删除被主键左前缀或复合索引完全覆盖的冗余索引
DROP INDEX IF EXISTS checkpoint.checkpoints_thread_id_idx;
DROP INDEX IF EXISTS checkpoint.checkpoint_blobs_thread_id_idx;
DROP INDEX IF EXISTS checkpoint.checkpoint_writes_thread_id_idx;
DROP INDEX IF EXISTS conversation.ix_threads_owner_activity;

-- 2. 删除逻辑外键改造前遗留的冗余复合 UNIQUE 约束（均已被主键或小写唯一索引覆盖）
ALTER TABLE model_catalog.platforms DROP CONSTRAINT IF EXISTS platforms_user_id_id_key;
ALTER TABLE model_catalog.models DROP CONSTRAINT IF EXISTS models_user_id_id_key;
ALTER TABLE model_catalog.models DROP CONSTRAINT IF EXISTS models_user_id_id_kind_key;
ALTER TABLE model_catalog.models DROP CONSTRAINT IF EXISTS models_owner_platform_upstream_key;
ALTER TABLE knowledge.bases DROP CONSTRAINT IF EXISTS bases_id_user_id_key;
ALTER TABLE knowledge.documents DROP CONSTRAINT IF EXISTS documents_id_user_id_key;

-- 3. 补齐高频查询与后台清理任务的部分/复合索引
CREATE INDEX IF NOT EXISTS ix_users_created_at
    ON identity.users (created_at);

CREATE INDEX IF NOT EXISTS ix_sessions_owner_active_expires
    ON identity.sessions (user_id, expires_at DESC)
    WHERE revoked_at IS NULL;

CREATE INDEX IF NOT EXISTS ix_sessions_revoked_at
    ON identity.sessions (revoked_at)
    WHERE revoked_at IS NOT NULL;

CREATE INDEX IF NOT EXISTS ix_refresh_tokens_used_at
    ON identity.refresh_tokens (used_at)
    WHERE used_at IS NOT NULL;

CREATE INDEX IF NOT EXISTS ix_run_attempts_running_created
    ON conversation.run_attempts (created_at)
    WHERE status = 'running';

CREATE INDEX IF NOT EXISTS ix_run_attempts_finished_at
    ON conversation.run_attempts (finished_at)
    WHERE finished_at IS NOT NULL;

CREATE INDEX IF NOT EXISTS ix_run_attempts_created_status
    ON conversation.run_attempts (created_at, status);

CREATE INDEX IF NOT EXISTS ix_documents_owner_kb_ready
    ON knowledge.documents (user_id, kb_id)
    WHERE status = 'ready' AND enabled = true;

CREATE INDEX IF NOT EXISTS ix_ingestion_jobs_doc_succeeded
    ON knowledge.ingestion_jobs (doc_id, id DESC)
    WHERE status = 'succeeded';

CREATE INDEX IF NOT EXISTS ix_ingestion_jobs_finished_at
    ON knowledge.ingestion_jobs (finished_at)
    WHERE finished_at IS NOT NULL;

CREATE INDEX IF NOT EXISTS ix_models_owner_kind_id
    ON model_catalog.models (user_id, kind, id);

CREATE INDEX IF NOT EXISTS ix_models_owner_upstream_lower
    ON model_catalog.models (user_id, lower(upstream_name));
