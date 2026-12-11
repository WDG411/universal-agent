BEGIN;

-- PostgreSQL 数据卷首次初始化时执行，直接建立当前最新业务表、触发器与索引。
-- 架构规范：全库统一采用「逻辑外键」，不建立物理 FOREIGN KEY 约束，所有关联一致性与级联清理均由后端应用层事务显式维护。
CREATE SCHEMA identity;       -- 账户、登录会话、刷新令牌与私有复刻音色
CREATE SCHEMA conversation;   -- 会话元数据与执行尝试记录
CREATE SCHEMA model_catalog;  -- 个人平台连接、模型参数、职责绑定与目录版本
CREATE SCHEMA knowledge;      -- 知识库、用户级解析设置、文档、入库队列与父块
CREATE SCHEMA system;         -- 全局系统治理配置、公告、发信邮箱池、运行指标与迁移版本

-- =============================================================================
-- 1. 身份与会话（identity）
-- =============================================================================

CREATE TABLE identity.users (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    username varchar(80) NOT NULL UNIQUE,
    email varchar(255) NOT NULL UNIQUE,
    password_hash varchar(255) NOT NULL,
    status varchar(30) NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'disabled')),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ix_users_created_at ON identity.users (created_at);

CREATE TABLE identity.roles (
    code varchar(40) PRIMARY KEY,
    name varchar(80) NOT NULL,
    description varchar(255) NOT NULL DEFAULT '',
    is_system boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE identity.permissions (
    code varchar(80) PRIMARY KEY,
    description varchar(255) NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE identity.role_permissions (
    role_code varchar(40) NOT NULL,        -- 逻辑外键 -> identity.roles.code
    permission_code varchar(80) NOT NULL,  -- 逻辑外键 -> identity.permissions.code
    PRIMARY KEY (role_code, permission_code)
);

CREATE TABLE identity.user_roles (
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    role_code varchar(40) NOT NULL,        -- 逻辑外键 -> identity.roles.code
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, role_code)
);
CREATE INDEX ix_user_roles_role ON identity.user_roles (role_code);

INSERT INTO identity.roles (code, name, description, is_system) VALUES
    ('admin', '管理员', '系统管理与服务治理角色（仅通过数据库手动分配）', true),
    ('user', '普通用户', '默认注册角色，可使用对话、知识库与个人设置', true);

INSERT INTO identity.permissions (code, description) VALUES
    ('console:access', '访问系统管理控制台'),
    ('console:analytics:read', '查看系统数据大屏与运行统计'),
    ('console:users:read', '查看全站用户列表与会话概况'),
    ('console:users:write', '启用/禁用用户账号与强制下线会话'),
    ('console:users:assign_roles', '为用户分配或收回角色'),
    ('console:roles:read', '查看角色清单与权限矩阵'),
    ('console:roles:write', '新建、编辑、删除自定义角色及权限绑定'),
    ('console:apis:read', '查看受控接口开关清单'),
    ('console:apis:write', '切换受控接口开放状态'),
    ('console:announcements:read', '查看全部系统公告（含草稿）'),
    ('console:announcements:write', '新建、编辑、发布/下线与删除系统公告'),
    ('console:mail:read', '查看发信邮箱池配置'),
    ('console:mail:write', '新建、编辑、启停、测试与删除发信邮箱'),
    ('system:settings:write', '修改全局服务治理设置');

INSERT INTO identity.role_permissions (role_code, permission_code) VALUES
    ('admin', 'console:access'),
    ('admin', 'console:analytics:read'),
    ('admin', 'console:users:read'),
    ('admin', 'console:users:write'),
    ('admin', 'console:users:assign_roles'),
    ('admin', 'console:roles:read'),
    ('admin', 'console:roles:write'),
    ('admin', 'console:apis:read'),
    ('admin', 'console:apis:write'),
    ('admin', 'console:announcements:read'),
    ('admin', 'console:announcements:write'),
    ('admin', 'console:mail:read'),
    ('admin', 'console:mail:write'),
    ('admin', 'system:settings:write');

CREATE TABLE identity.sessions (
    id uuid PRIMARY KEY,
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    revoked_at timestamptz
);
CREATE INDEX ix_sessions_owner ON identity.sessions (user_id);
CREATE INDEX ix_sessions_expires_at ON identity.sessions (expires_at);
CREATE INDEX ix_sessions_owner_active_expires ON identity.sessions (user_id, expires_at DESC) WHERE revoked_at IS NULL;
CREATE INDEX ix_sessions_revoked_at ON identity.sessions (revoked_at) WHERE revoked_at IS NOT NULL;

CREATE TABLE identity.refresh_tokens (
    token_hash bytea PRIMARY KEY,
    session_id uuid NOT NULL,              -- 逻辑外键 -> identity.sessions.id
    issued_at timestamptz NOT NULL DEFAULT now(),
    used_at timestamptz
);
CREATE INDEX ix_refresh_tokens_session ON identity.refresh_tokens (session_id);
CREATE INDEX ix_refresh_tokens_used_at ON identity.refresh_tokens (used_at) WHERE used_at IS NOT NULL;

-- =============================================================================
-- 2. 会话与执行尝试（conversation）
-- =============================================================================

CREATE TABLE conversation.threads (
    id uuid PRIMARY KEY,
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    title varchar(200) NOT NULL DEFAULT '新会话',
    title_source varchar(20) NOT NULL DEFAULT 'default' CHECK (title_source IN ('default', 'auto', 'user')),
    pinned_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ix_threads_owner_pin_activity ON conversation.threads (user_id, pinned_at DESC NULLS LAST, updated_at DESC);

CREATE TABLE conversation.run_attempts (
    id uuid PRIMARY KEY,
    thread_id uuid NOT NULL,               -- 逻辑外键 -> conversation.threads.id
    graph_version text NOT NULL,
    operation varchar(16) NOT NULL CHECK (operation IN ('start', 'resume')),
    status varchar(16) NOT NULL CHECK (status IN ('running', 'completed', 'interrupted', 'cancelled', 'error')),
    created_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz,
    CHECK ((status = 'running') = (finished_at IS NULL))
);
CREATE INDEX ix_run_attempts_thread_time ON conversation.run_attempts (thread_id, created_at);
CREATE INDEX ix_run_attempts_running_created ON conversation.run_attempts (created_at) WHERE status = 'running';
CREATE INDEX ix_run_attempts_finished_at ON conversation.run_attempts (finished_at) WHERE finished_at IS NOT NULL;
CREATE INDEX ix_run_attempts_created_status ON conversation.run_attempts (created_at, status);

-- =============================================================================
-- 3. 模型目录与默认职责（model_catalog）
-- =============================================================================

CREATE TABLE model_catalog.platforms (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    name text NOT NULL CHECK (length(btrim(name)) > 0),
    provider text NOT NULL CHECK (provider IN ('ollama', 'dashscope', 'openai', 'deepseek')),
    base_url text,
    api_key_ciphertext bytea,
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE model_catalog.models (
    id text PRIMARY KEY DEFAULT gen_random_uuid()::text,
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    catalog_id uuid NOT NULL UNIQUE DEFAULT gen_random_uuid(),
    display_name text NOT NULL CHECK (length(display_name) > 0),
    upstream_name text NOT NULL CHECK (length(btrim(upstream_name)) > 0),
    platform_id uuid NOT NULL,             -- 逻辑外键 -> model_catalog.platforms.id
    kind text NOT NULL CONSTRAINT models_kind_check CHECK (kind IN ('chat', 'embedding', 'rerank', 'asr', 'tts', 'vision')),
    enabled boolean NOT NULL DEFAULT true,
    temperature double precision CHECK (temperature BETWEEN 0 AND 2),
    max_tokens integer CHECK (max_tokens > 0),
    disable_thinking boolean NOT NULL DEFAULT false,
    dimensions integer CHECK (dimensions > 0),
    quota_total bigint CHECK (quota_total IS NULL OR quota_total >= 0),
    quota_used bigint NOT NULL DEFAULT 0 CHECK (quota_used >= 0),
    quota_unit text,
    quota_reset_policy text,
    quota_expires_at timestamptz,
    quota_exhausted boolean NOT NULL DEFAULT false,
    updated_at timestamptz NOT NULL DEFAULT now(),
    CHECK ((kind = 'embedding') = (dimensions IS NOT NULL)),
    CHECK (kind = 'chat' OR (temperature IS NULL AND max_tokens IS NULL AND NOT disable_thinking))
);
CREATE INDEX ix_models_platform ON model_catalog.models (platform_id);
CREATE UNIQUE INDEX ux_models_owner_platform_upstream_lower ON model_catalog.models (user_id, platform_id, lower(upstream_name));
CREATE INDEX ix_models_owner_kind_id ON model_catalog.models (user_id, kind, id);
CREATE INDEX ix_models_owner_upstream_lower ON model_catalog.models (user_id, lower(upstream_name));

CREATE TABLE model_catalog.role_bindings (
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    role text NOT NULL,
    kind text NOT NULL,
    model_id text NOT NULL,                -- 逻辑外键 -> model_catalog.models.id
    PRIMARY KEY (user_id, role)
);
CREATE INDEX ix_role_bindings_owner_model ON model_catalog.role_bindings (user_id, model_id);

CREATE TABLE model_catalog.revision (
    user_id bigint PRIMARY KEY,            -- 逻辑外键 -> identity.users.id
    version bigint NOT NULL DEFAULT 0
);

CREATE FUNCTION model_catalog.initialize_account() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO model_catalog.revision (user_id) VALUES (NEW.id);
    RETURN NEW;
END;
$$;

CREATE TRIGGER initialize_model_catalog
AFTER INSERT ON identity.users
FOR EACH ROW EXECUTE FUNCTION model_catalog.initialize_account();

-- =============================================================================
-- 4. 私有复刻音色（identity.voice_profiles）
-- =============================================================================

CREATE TABLE identity.voice_profiles (
    id uuid PRIMARY KEY,
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    model_id text NOT NULL,                -- 逻辑外键 -> model_catalog.models.id
    name varchar(80) NOT NULL CHECK (length(btrim(name)) > 0),
    upstream_voice_id text NOT NULL CHECK (length(btrim(upstream_voice_id)) > 0),
    status varchar(16) NOT NULL CHECK (status IN ('pending', 'ready', 'failed')),
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ix_voice_profiles_owner ON identity.voice_profiles (user_id, created_at DESC);
CREATE INDEX ix_voice_profiles_model ON identity.voice_profiles (model_id);

-- =============================================================================
-- 5. 知识库、用户解析设置、入库队列与父块（knowledge）
-- =============================================================================

CREATE TABLE knowledge.user_settings (
    user_id bigint PRIMARY KEY,            -- 逻辑外键 -> identity.users.id
    mineru_token_ciphertext bytea,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE knowledge.bases (
    id uuid PRIMARY KEY,
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    name varchar(120) NOT NULL,
    description varchar(500) NOT NULL DEFAULT '',
    embedding_model text NOT NULL DEFAULT '', -- 逻辑外键 -> model_catalog.models.id（选填默认向量模型，单文档入库可覆盖）
    config jsonb NOT NULL CHECK (jsonb_typeof(config) = 'object'),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    rerank_model text GENERATED ALWAYS AS (NULLIF(config->>'rerank_model', '')) STORED -- 逻辑外键 -> model_catalog.models.id
);
CREATE INDEX ix_bases_owner_activity ON knowledge.bases (user_id, updated_at DESC);
CREATE INDEX ix_bases_embedding_model ON knowledge.bases (embedding_model);
CREATE INDEX ix_bases_owner_embedding_model ON knowledge.bases (user_id, embedding_model);
CREATE INDEX ix_bases_owner_rerank_model ON knowledge.bases (user_id, rerank_model);

CREATE TABLE knowledge.documents (
    id uuid PRIMARY KEY,
    kb_id uuid NOT NULL,                   -- 逻辑外键 -> knowledge.bases.id
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    file_name varchar(255) NOT NULL,
    file_type varchar(30) NOT NULL,
    size_bytes bigint NOT NULL CHECK (size_bytes > 0),
    storage_path text NOT NULL UNIQUE,
    enabled boolean NOT NULL DEFAULT true,
    status varchar(30) NOT NULL DEFAULT 'uploaded' CHECK (status IN ('uploaded', 'processing', 'ready', 'failed')),
    parent_chunks integer NOT NULL DEFAULT 0,
    child_chunks integer NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CHECK (
        (status = 'ready' AND parent_chunks > 0 AND child_chunks > 0)
        OR (status <> 'ready' AND parent_chunks = 0 AND child_chunks = 0)
    )
);
CREATE INDEX ix_documents_base_time ON knowledge.documents (kb_id, created_at DESC);
CREATE INDEX ix_documents_owner_time ON knowledge.documents (user_id, created_at DESC);
CREATE INDEX ix_documents_owner_kb_ready ON knowledge.documents (user_id, kb_id) WHERE status = 'ready' AND enabled = true;

CREATE TABLE knowledge.ingestion_jobs (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    doc_id uuid NOT NULL,                  -- 逻辑外键 -> knowledge.documents.id
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    status varchar(16) NOT NULL DEFAULT 'queued'
        CHECK (status IN ('queued', 'parsing', 'indexing', 'succeeded', 'failed')),
    chunking jsonb NOT NULL CHECK (jsonb_typeof(chunking) = 'object'),
    reuse_parent_chunks boolean NOT NULL DEFAULT false,
    embedding_model text NOT NULL CHECK (length(embedding_model) > 0), -- 逻辑外键 -> model_catalog.models.id
    catalog_id uuid,
    lease_token uuid,
    lease_until timestamptz,
    error_message varchar(1000),
    queued_at timestamptz NOT NULL DEFAULT now(),
    started_at timestamptz,
    finished_at timestamptz,
    CHECK ((status IN ('succeeded', 'failed')) = (finished_at IS NOT NULL)),
    CHECK ((status = 'failed') = (error_message IS NOT NULL)),
    CHECK (status = 'queued' OR started_at IS NOT NULL)
);
CREATE INDEX ix_ingestion_jobs_doc_history ON knowledge.ingestion_jobs (doc_id, id DESC);
CREATE UNIQUE INDEX ux_ingestion_jobs_active_doc ON knowledge.ingestion_jobs (doc_id)
    WHERE status IN ('queued', 'parsing', 'indexing');
CREATE INDEX ix_ingestion_jobs_fifo ON knowledge.ingestion_jobs (queued_at, id)
    WHERE status IN ('queued', 'parsing', 'indexing');
CREATE INDEX ix_ingestion_jobs_lease ON knowledge.ingestion_jobs (lease_until, queued_at, id)
    WHERE status IN ('queued', 'parsing', 'indexing');
CREATE INDEX ix_ingestion_jobs_embedding_model ON knowledge.ingestion_jobs (embedding_model);
CREATE INDEX ix_ingestion_jobs_owner_embedding_history ON knowledge.ingestion_jobs (user_id, embedding_model, id DESC);
CREATE INDEX ix_ingestion_jobs_doc_succeeded ON knowledge.ingestion_jobs (doc_id, id DESC) WHERE status = 'succeeded';
CREATE INDEX ix_ingestion_jobs_finished_at ON knowledge.ingestion_jobs (finished_at) WHERE finished_at IS NOT NULL;

CREATE TABLE knowledge.parent_chunks (
    id uuid PRIMARY KEY,
    doc_id uuid NOT NULL,                  -- 逻辑外键 -> knowledge.documents.id
    section_path text[] NOT NULL DEFAULT '{}',
    content text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ix_parent_chunks_doc ON knowledge.parent_chunks (doc_id);


-- =============================================================================
-- 6. 系统治理配置（system）
-- =============================================================================

CREATE TABLE system.settings (
    key varchar(80) PRIMARY KEY,
    value jsonb NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    updated_by bigint                      -- 逻辑外键 -> identity.users.id
);

INSERT INTO system.settings (key, value) VALUES
    ('registration_enabled', 'true'::jsonb);


CREATE TABLE system.announcements (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    title varchar(120) NOT NULL CHECK (length(btrim(title)) > 0),
    content text NOT NULL CHECK (length(btrim(content)) > 0),
    level varchar(16) NOT NULL DEFAULT 'info' CHECK (level IN ('info', 'warning', 'important')),
    published boolean NOT NULL DEFAULT false,
    created_by bigint,                     -- 逻辑外键 -> identity.users.id
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ix_announcements_published_updated ON system.announcements (published, updated_at DESC);


CREATE TABLE system.mail_accounts (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name varchar(80) NOT NULL CHECK (length(btrim(name)) > 0),
    smtp_host varchar(255) NOT NULL CHECK (length(btrim(smtp_host)) > 0),
    smtp_port integer NOT NULL CHECK (smtp_port BETWEEN 1 AND 65535),
    use_tls boolean NOT NULL DEFAULT true,
    username varchar(255) NOT NULL CHECK (length(btrim(username)) > 0),
    password_ciphertext bytea NOT NULL,
    from_email varchar(255) NOT NULL CHECK (length(btrim(from_email)) > 0),
    from_name varchar(120) NOT NULL DEFAULT 'Universal Agent',
    enabled boolean NOT NULL DEFAULT true,
    priority integer NOT NULL DEFAULT 100 CHECK (priority BETWEEN 0 AND 10000),
    last_used_at timestamptz,
    last_error varchar(500),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ix_mail_accounts_dispatch ON system.mail_accounts (enabled, priority ASC, last_used_at ASC NULLS FIRST);


CREATE TABLE system.daily_metrics (
    metric_date date PRIMARY KEY,
    active_users integer NOT NULL DEFAULT 0 CHECK (active_users >= 0),
    new_users integer NOT NULL DEFAULT 0 CHECK (new_users >= 0),
    chat_runs integer NOT NULL DEFAULT 0 CHECK (chat_runs >= 0),
    chat_runs_completed integer NOT NULL DEFAULT 0 CHECK (chat_runs_completed >= 0),
    chat_runs_failed integer NOT NULL DEFAULT 0 CHECK (chat_runs_failed >= 0),
    documents_uploaded integer NOT NULL DEFAULT 0 CHECK (documents_uploaded >= 0),
    mail_sent integer NOT NULL DEFAULT 0 CHECK (mail_sent >= 0),
    mail_failed integer NOT NULL DEFAULT 0 CHECK (mail_failed >= 0),
    api_requests integer NOT NULL DEFAULT 0 CHECK (api_requests >= 0),
    extra jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(extra) = 'object'),
    updated_at timestamptz NOT NULL DEFAULT now()
);


CREATE TABLE system.schema_migrations (
    version varchar(120) PRIMARY KEY,
    checksum varchar(64) NOT NULL,
    applied_at timestamptz NOT NULL DEFAULT now()
);

COMMIT;
