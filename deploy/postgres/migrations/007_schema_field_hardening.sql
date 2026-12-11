-- 007: 数据库字段级加固（Tier 1 约束与 updated_at 触发器 + Tier 2 向后兼容增量字段）。
-- 全程幂等：新增列均使用 IF NOT EXISTS，非空列按「可空新增 -> 历史回填 -> SET NOT NULL」三步执行；
-- 新增 CHECK 约束采用 NOT VALID + VALIDATE CONSTRAINT，避免在线长锁表。

-- =============================================================================
-- 1. Tier 2 增量字段与类型升级（向后兼容）
-- =============================================================================

-- 1.1 identity.users：记录最近登录时间
ALTER TABLE identity.users
    ADD COLUMN IF NOT EXISTS last_login_at timestamptz;

-- 1.2 identity.sessions：补充设备来源与最近活跃时间，支撑多端会话治理
ALTER TABLE identity.sessions
    ADD COLUMN IF NOT EXISTS ip_address inet,
    ADD COLUMN IF NOT EXISTS user_agent text,
    ADD COLUMN IF NOT EXISTS last_seen_at timestamptz;

-- 1.3 identity.voice_profiles：补充失败原因与更新时间（与 knowledge.ingestion_jobs 对称）
ALTER TABLE identity.voice_profiles
    ADD COLUMN IF NOT EXISTS error_message varchar(500),
    ADD COLUMN IF NOT EXISTS updated_at timestamptz NOT NULL DEFAULT now();

-- 1.4 conversation.run_attempts：补充 user_id 与失败上下文，避免用户维度统计强制回表 JOIN threads
ALTER TABLE conversation.run_attempts
    ADD COLUMN IF NOT EXISTS user_id bigint,
    ADD COLUMN IF NOT EXISTS error_code varchar(64),
    ADD COLUMN IF NOT EXISTS error_message varchar(1000);

UPDATE conversation.run_attempts AS a
SET user_id = t.user_id
FROM conversation.threads AS t
WHERE a.thread_id = t.id
  AND a.user_id IS NULL;

CREATE INDEX IF NOT EXISTS ix_run_attempts_user_created
    ON conversation.run_attempts (user_id, created_at DESC)
    WHERE user_id IS NOT NULL;

-- 1.5 model_catalog：补齐 created_at / updated_at 审计时间戳
ALTER TABLE model_catalog.platforms
    ADD COLUMN IF NOT EXISTS created_at timestamptz;
UPDATE model_catalog.platforms
SET created_at = updated_at
WHERE created_at IS NULL;
ALTER TABLE model_catalog.platforms
    ALTER COLUMN created_at SET DEFAULT now(),
    ALTER COLUMN created_at SET NOT NULL;

ALTER TABLE model_catalog.models
    ADD COLUMN IF NOT EXISTS created_at timestamptz;
UPDATE model_catalog.models
SET created_at = updated_at
WHERE created_at IS NULL;
ALTER TABLE model_catalog.models
    ALTER COLUMN created_at SET DEFAULT now(),
    ALTER COLUMN created_at SET NOT NULL;

ALTER TABLE model_catalog.role_bindings
    ADD COLUMN IF NOT EXISTS updated_at timestamptz NOT NULL DEFAULT now();

ALTER TABLE model_catalog.revision
    ADD COLUMN IF NOT EXISTS updated_at timestamptz NOT NULL DEFAULT now();

-- 1.6 knowledge.documents：补充 SHA-256 内容摘要与 MIME 类型
ALTER TABLE knowledge.documents
    ADD COLUMN IF NOT EXISTS content_sha256 char(64),
    ADD COLUMN IF NOT EXISTS mime_type varchar(120);

CREATE INDEX IF NOT EXISTS ix_documents_owner_sha256
    ON knowledge.documents (user_id, content_sha256)
    WHERE content_sha256 IS NOT NULL;

-- 1.7 knowledge.parent_chunks：补充确定性父块序号 chunk_index 与字符数 char_count
ALTER TABLE knowledge.parent_chunks
    ADD COLUMN IF NOT EXISTS chunk_index integer,
    ADD COLUMN IF NOT EXISTS char_count integer;

WITH numbered AS (
    SELECT id,
           (ROW_NUMBER() OVER (PARTITION BY doc_id ORDER BY created_at ASC, id ASC) - 1)::integer AS seq
    FROM knowledge.parent_chunks
    WHERE chunk_index IS NULL
)
UPDATE knowledge.parent_chunks AS p
SET chunk_index = n.seq
FROM numbered AS n
WHERE p.id = n.id;

UPDATE knowledge.parent_chunks
SET char_count = char_length(content)
WHERE char_count IS NULL;

ALTER TABLE knowledge.parent_chunks
    ALTER COLUMN chunk_index SET DEFAULT 0,
    ALTER COLUMN chunk_index SET NOT NULL,
    ALTER COLUMN char_count SET DEFAULT 0,
    ALTER COLUMN char_count SET NOT NULL;

CREATE UNIQUE INDEX IF NOT EXISTS ux_parent_chunks_doc_index
    ON knowledge.parent_chunks (doc_id, chunk_index);

-- 1.8 system.daily_metrics：api_requests 升级为 bigint，防高频请求日计数溢出
ALTER TABLE system.daily_metrics
    ALTER COLUMN api_requests TYPE bigint;

-- =============================================================================
-- 2. 历史脏数据兜底修正（确保后续 VALIDATE CONSTRAINT 100% 通过）
-- =============================================================================

-- 清理非活跃入库任务残留租约或半边租约
UPDATE knowledge.ingestion_jobs
SET lease_token = NULL,
    lease_until = NULL
WHERE (status NOT IN ('parsing', 'indexing') AND (lease_token IS NOT NULL OR lease_until IS NOT NULL))
   OR ((lease_token IS NULL) <> (lease_until IS NULL));

-- 修正因跨容器时钟微偏移导致的 started_at < queued_at 或 finished_at < started_at
UPDATE knowledge.ingestion_jobs
SET started_at = queued_at
WHERE started_at IS NOT NULL AND started_at < queued_at;

UPDATE knowledge.ingestion_jobs
SET finished_at = started_at
WHERE finished_at IS NOT NULL AND started_at IS NOT NULL AND finished_at < started_at;

UPDATE conversation.run_attempts
SET finished_at = created_at
WHERE finished_at IS NOT NULL AND finished_at < created_at;

-- =============================================================================
-- 3. Tier 1 非空去空白、枚举、时序与租约成对 CHECK 约束（幂等 + NOT VALID/VALIDATE）
-- =============================================================================

DO $$
DECLARE
    rec record;
BEGIN
    FOR rec IN
        SELECT *
        FROM (VALUES
            ('identity', 'users', 'ck_users_username_nonblank', 'length(btrim(username)) > 0'),
            ('identity', 'users', 'ck_users_email_nonblank', 'length(btrim(email)) > 0'),
            ('identity', 'roles', 'ck_roles_code_nonblank', 'length(btrim(code)) > 0'),
            ('identity', 'roles', 'ck_roles_name_nonblank', 'length(btrim(name)) > 0'),
            ('identity', 'permissions', 'ck_permissions_code_nonblank', 'length(btrim(code)) > 0'),
            ('identity', 'sessions', 'ck_sessions_expires_after_created', 'expires_at > created_at'),
            ('conversation', 'threads', 'ck_threads_title_nonblank', 'length(btrim(title)) > 0'),
            ('conversation', 'run_attempts', 'ck_run_attempts_finished_after_created', 'finished_at IS NULL OR finished_at >= created_at'),
            ('model_catalog', 'platforms', 'ck_platforms_base_url_nonblank', 'base_url IS NULL OR length(btrim(base_url)) > 0'),
            ('model_catalog', 'models', 'ck_models_display_name_nonblank', 'length(btrim(display_name)) > 0'),
            ('model_catalog', 'models', 'ck_models_quota_unit', 'quota_unit IS NULL OR quota_unit IN (''tokens'', ''chars'', ''seconds'', ''calls'')'),
            ('model_catalog', 'models', 'ck_models_quota_reset_policy', 'quota_reset_policy IS NULL OR quota_reset_policy IN (''once'', ''monthly'')'),
            ('model_catalog', 'role_bindings', 'ck_role_bindings_role', 'role IN (''router'', ''chitchat'', ''normal'', ''reviewer'', ''query_expansion'', ''embedding'', ''rerank'', ''document_repair'', ''chunking_advisor'')'),
            ('model_catalog', 'role_bindings', 'ck_role_bindings_kind', 'kind IN (''chat'', ''embedding'', ''rerank'')'),
            ('model_catalog', 'revision', 'ck_revision_version_nonneg', 'version >= 0'),
            ('knowledge', 'bases', 'ck_bases_name_nonblank', 'length(btrim(name)) > 0'),
            ('knowledge', 'documents', 'ck_documents_file_name_nonblank', 'length(btrim(file_name)) > 0'),
            ('knowledge', 'documents', 'ck_documents_file_type_nonblank', 'length(btrim(file_type)) > 0'),
            ('knowledge', 'documents', 'ck_documents_content_sha256', 'content_sha256 IS NULL OR content_sha256 ~ ''^[0-9a-f]{64}$'''),
            ('knowledge', 'ingestion_jobs', 'ck_ingestion_jobs_lease_pair', '(lease_token IS NULL) = (lease_until IS NULL)'),
            ('knowledge', 'ingestion_jobs', 'ck_ingestion_jobs_lease_active_only', 'status IN (''parsing'', ''indexing'') OR lease_token IS NULL'),
            ('knowledge', 'ingestion_jobs', 'ck_ingestion_jobs_started_after_queued', 'started_at IS NULL OR started_at >= queued_at'),
            ('knowledge', 'ingestion_jobs', 'ck_ingestion_jobs_finished_after_started', 'finished_at IS NULL OR (started_at IS NOT NULL AND finished_at >= started_at)'),
            ('knowledge', 'parent_chunks', 'ck_parent_chunks_index_nonneg', 'chunk_index >= 0'),
            ('knowledge', 'parent_chunks', 'ck_parent_chunks_char_count_nonneg', 'char_count >= 0'),
            ('system', 'settings', 'ck_settings_key_nonblank', 'length(btrim(key)) > 0')
        ) AS t(schema_name, table_name, constraint_name, check_expr)
    LOOP
        IF NOT EXISTS (
            SELECT 1
            FROM pg_constraint c
            JOIN pg_class r ON r.oid = c.conrelid
            JOIN pg_namespace n ON n.oid = r.relnamespace
            WHERE n.nspname = rec.schema_name
              AND r.relname = rec.table_name
              AND c.conname = rec.constraint_name
        ) THEN
            EXECUTE format(
                'ALTER TABLE %I.%I ADD CONSTRAINT %I CHECK (%s) NOT VALID',
                rec.schema_name, rec.table_name, rec.constraint_name, rec.check_expr
            );
            EXECUTE format(
                'ALTER TABLE %I.%I VALIDATE CONSTRAINT %I',
                rec.schema_name, rec.table_name, rec.constraint_name
            );
        END IF;
    END LOOP;
END;
$$;

-- =============================================================================
-- 4. 通用 updated_at 自动维护触发器（覆盖全库 14 张含 updated_at 的表）
-- =============================================================================

CREATE OR REPLACE FUNCTION system.touch_updated_at() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.updated_at := now();
    RETURN NEW;
END;
$$;

DO $$
DECLARE
    tbl record;
    trg_name text;
BEGIN
    FOR tbl IN
        SELECT *
        FROM (VALUES
            ('identity', 'users'),
            ('identity', 'voice_profiles'),
            ('conversation', 'threads'),
            ('model_catalog', 'platforms'),
            ('model_catalog', 'models'),
            ('model_catalog', 'role_bindings'),
            ('model_catalog', 'revision'),
            ('knowledge', 'user_settings'),
            ('knowledge', 'bases'),
            ('knowledge', 'documents'),
            ('system', 'settings'),
            ('system', 'announcements'),
            ('system', 'mail_accounts'),
            ('system', 'daily_metrics')
        ) AS t(schema_name, table_name)
    LOOP
        trg_name := format('trg_%s_touch_updated_at', tbl.table_name);
        EXECUTE format('DROP TRIGGER IF EXISTS %I ON %I.%I', trg_name, tbl.schema_name, tbl.table_name);
        EXECUTE format(
            'CREATE TRIGGER %I BEFORE UPDATE ON %I.%I FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at()',
            trg_name, tbl.schema_name, tbl.table_name
        );
    END LOOP;
END;
$$;
