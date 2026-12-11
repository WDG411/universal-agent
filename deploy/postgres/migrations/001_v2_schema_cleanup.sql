-- v2 数据库基线清理与加固幂等迁移（2026-12-11）
-- 设计目标：
-- 1. 在已运行的 v1/007 线上库（debian-g15）上安全、幂等地追平至冻结的 v2 基线；
-- 2. 在由 v2 `01-schema.sql` 初始化的全新空库上执行时 100% 为安全空操作（no-op）。

-- =============================================================================
-- 1. 删除无用 / 冗余列、约束与索引
-- =============================================================================

ALTER TABLE system.daily_metrics
    DROP COLUMN IF EXISTS extra;

ALTER TABLE model_catalog.role_bindings
    DROP CONSTRAINT IF EXISTS ck_role_bindings_kind,
    DROP COLUMN IF EXISTS kind;

DROP INDEX IF EXISTS knowledge.ix_documents_owner_sha256;
ALTER TABLE knowledge.documents
    DROP CONSTRAINT IF EXISTS ck_documents_content_sha256,
    DROP COLUMN IF EXISTS content_sha256,
    DROP COLUMN IF EXISTS mime_type;

ALTER TABLE knowledge.parent_chunks
    DROP CONSTRAINT IF EXISTS ck_parent_chunks_char_count_nonneg,
    DROP COLUMN IF EXISTS char_count;

ALTER TABLE identity.voice_profiles
    DROP COLUMN IF EXISTS error_message;

DROP INDEX IF EXISTS knowledge.ix_parent_chunks_doc;
DROP INDEX IF EXISTS knowledge.ix_bases_embedding_model;
DROP INDEX IF EXISTS knowledge.ix_ingestion_jobs_embedding_model;
DROP INDEX IF EXISTS identity.ix_voice_profiles_model;

-- =============================================================================
-- 2. 新增 / 替换缺失或次优索引
-- =============================================================================

CREATE INDEX IF NOT EXISTS ix_platforms_owner_name
    ON model_catalog.platforms (user_id, name, id);

CREATE INDEX IF NOT EXISTS ix_documents_created_at
    ON knowledge.documents (created_at);

CREATE INDEX IF NOT EXISTS ix_voice_profiles_owner_model
    ON identity.voice_profiles (user_id, model_id);

-- =============================================================================
-- 3. 收紧 conversation.run_attempts.user_id 为 NOT NULL 并重建索引
-- =============================================================================

UPDATE conversation.run_attempts ra
SET user_id = t.user_id
FROM conversation.threads t
WHERE ra.thread_id = t.id
  AND ra.user_id IS NULL;

DELETE FROM conversation.run_attempts
WHERE user_id IS NULL;

DO $$
BEGIN
    IF EXISTS (
        SELECT 1
        FROM information_schema.columns
        WHERE table_schema = 'conversation'
          AND table_name = 'run_attempts'
          AND column_name = 'user_id'
          AND is_nullable = 'YES'
    ) THEN
        ALTER TABLE conversation.run_attempts
            ALTER COLUMN user_id SET NOT NULL;
    END IF;
END;
$$;

DROP INDEX IF EXISTS conversation.ix_run_attempts_user_created;
CREATE INDEX ix_run_attempts_user_created
    ON conversation.run_attempts (user_id, created_at DESC);

-- =============================================================================
-- 4. 修复 / 守卫 updated_at 触发器（避免非编辑字段更新污染 updated_at）
-- =============================================================================

DROP TRIGGER IF EXISTS trg_threads_touch_updated_at ON conversation.threads;
CREATE TRIGGER trg_threads_touch_updated_at
BEFORE UPDATE ON conversation.threads
FOR EACH ROW
WHEN (
    OLD.title IS DISTINCT FROM NEW.title
    OR OLD.title_source IS DISTINCT FROM NEW.title_source
)
EXECUTE FUNCTION system.touch_updated_at();

DROP TRIGGER IF EXISTS trg_users_touch_updated_at ON identity.users;
CREATE TRIGGER trg_users_touch_updated_at
BEFORE UPDATE ON identity.users
FOR EACH ROW
WHEN (
    OLD.username IS DISTINCT FROM NEW.username
    OR OLD.email IS DISTINCT FROM NEW.email
    OR OLD.password_hash IS DISTINCT FROM NEW.password_hash
    OR OLD.status IS DISTINCT FROM NEW.status
)
EXECUTE FUNCTION system.touch_updated_at();

DROP TRIGGER IF EXISTS trg_models_touch_updated_at ON model_catalog.models;
CREATE TRIGGER trg_models_touch_updated_at
BEFORE UPDATE ON model_catalog.models
FOR EACH ROW
WHEN (
    OLD.user_id IS DISTINCT FROM NEW.user_id
    OR OLD.catalog_id IS DISTINCT FROM NEW.catalog_id
    OR OLD.display_name IS DISTINCT FROM NEW.display_name
    OR OLD.upstream_name IS DISTINCT FROM NEW.upstream_name
    OR OLD.platform_id IS DISTINCT FROM NEW.platform_id
    OR OLD.kind IS DISTINCT FROM NEW.kind
    OR OLD.enabled IS DISTINCT FROM NEW.enabled
    OR OLD.temperature IS DISTINCT FROM NEW.temperature
    OR OLD.max_tokens IS DISTINCT FROM NEW.max_tokens
    OR OLD.disable_thinking IS DISTINCT FROM NEW.disable_thinking
    OR OLD.dimensions IS DISTINCT FROM NEW.dimensions
    OR OLD.quota_total IS DISTINCT FROM NEW.quota_total
    OR OLD.quota_unit IS DISTINCT FROM NEW.quota_unit
    OR OLD.quota_reset_policy IS DISTINCT FROM NEW.quota_reset_policy
    OR OLD.quota_expires_at IS DISTINCT FROM NEW.quota_expires_at
    OR OLD.quota_exhausted IS DISTINCT FROM NEW.quota_exhausted
)
EXECUTE FUNCTION system.touch_updated_at();

-- =============================================================================
-- 5. 邮箱小写 CHECK 约束与发信账号自然唯一索引
-- =============================================================================

UPDATE identity.users
SET email = lower(email)
WHERE email <> lower(email);

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1
        FROM pg_constraint c
        JOIN pg_class t ON t.oid = c.conrelid
        JOIN pg_namespace n ON n.oid = t.relnamespace
        WHERE n.nspname = 'identity'
          AND t.relname = 'users'
          AND c.conname = 'ck_users_email_lowercase'
    ) THEN
        ALTER TABLE identity.users
            ADD CONSTRAINT ck_users_email_lowercase CHECK (email = lower(email));
    END IF;
END;
$$;

UPDATE system.mail_accounts
SET from_email = lower(from_email)
WHERE from_email <> lower(from_email);

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1
        FROM pg_constraint c
        JOIN pg_class t ON t.oid = c.conrelid
        JOIN pg_namespace n ON n.oid = t.relnamespace
        WHERE n.nspname = 'system'
          AND t.relname = 'mail_accounts'
          AND c.conname = 'ck_mail_accounts_from_email_lowercase'
    ) THEN
        ALTER TABLE system.mail_accounts
            ADD CONSTRAINT ck_mail_accounts_from_email_lowercase CHECK (from_email = lower(from_email));
    END IF;
END;
$$;

CREATE UNIQUE INDEX IF NOT EXISTS ux_mail_accounts_endpoint
    ON system.mail_accounts (smtp_host, username, lower(from_email));
