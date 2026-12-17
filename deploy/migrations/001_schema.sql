-- agent-react v2 Phase 1 完整数据库迁移脚本（PostgreSQL 7 Schema 冻结基线）
-- 架构规范：
--   1. 全库统一采用「逻辑外键」（不声明物理 FOREIGN KEY / REFERENCES），关联一致性与级联清理由应用层事务 + Outbox 显式维护。
--   2. 严禁建立任何 LangGraph Checkpoint 表，对话历史全部落明文 conversation.messages / tool_calls / hitl_requests。
--   3. SEC-01：identity.users.password_hash 采用可逆 AES-256-GCM 密文（格式 pwd:<key_version>:<base64>），支持管理员查看与协助重置。
--   4. 全部 DDL 语句幂等可执行（IF NOT EXISTS / CREATE OR REPLACE / ON CONFLICT DO NOTHING）。

BEGIN;

CREATE EXTENSION IF NOT EXISTS pgcrypto;

-- =============================================================================
-- 7 Schemas
-- =============================================================================
CREATE SCHEMA IF NOT EXISTS identity;       -- 账户、RBAC、可撤销会话、刷新令牌、私有复刻音色
CREATE SCHEMA IF NOT EXISTS conversation;   -- 会话、执行尝试、明文消息、工具调用、HITL 审批与合规状态
CREATE SCHEMA IF NOT EXISTS model_catalog;  -- 个人平台连接、模型参数与额度追踪、职责绑定、目录版本
CREATE SCHEMA IF NOT EXISTS knowledge;      -- 知识库、用户解析凭据、文档、入库作业、父块
CREATE SCHEMA IF NOT EXISTS system;         -- 系统配置、提示词、公告、Android 发版记录、发信邮箱、运行指标与迁移记录
CREATE SCHEMA IF NOT EXISTS infra;          -- Transactional Outbox 与事件消费幂等去重表
CREATE SCHEMA IF NOT EXISTS memory;         -- 长期记忆条目与提炼作业（仅用于文字聊天，不进入语音链路）

-- 通用 updated_at 自动维护触发器函数
CREATE OR REPLACE FUNCTION system.touch_updated_at() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.updated_at := now();
    RETURN NEW;
END;
$$;

-- =============================================================================
-- 1. identity Schema
-- =============================================================================

CREATE TABLE IF NOT EXISTS identity.users (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    username varchar(80) NOT NULL UNIQUE
        CONSTRAINT ck_users_username_nonblank CHECK (length(btrim(username)) > 0),
    email varchar(255) NOT NULL UNIQUE
        CONSTRAINT ck_users_email_nonblank CHECK (length(btrim(email)) > 0)
        CONSTRAINT ck_users_email_lowercase CHECK (email = lower(email)),
    -- SEC-01: 可逆 AES-256-GCM 密文，格式 pwd:<key_version>:<base64(nonce||ciphertext||tag)>
    password_hash text NOT NULL
        CONSTRAINT ck_users_password_hash_nonblank CHECK (length(btrim(password_hash)) > 0),
    password_key_version varchar(32) NOT NULL DEFAULT 'v1'
        CONSTRAINT ck_users_password_key_version_nonblank CHECK (length(btrim(password_key_version)) > 0),
    status varchar(30) NOT NULL DEFAULT 'active'
        CONSTRAINT ck_users_status CHECK (status IN ('active', 'disabled')),
    last_login_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS ix_users_created_at ON identity.users (created_at);
CREATE INDEX IF NOT EXISTS ix_users_key_version ON identity.users (password_key_version);

DROP TRIGGER IF EXISTS trg_users_touch_updated_at ON identity.users;
CREATE TRIGGER trg_users_touch_updated_at
BEFORE UPDATE ON identity.users
FOR EACH ROW
WHEN (
    OLD.username IS DISTINCT FROM NEW.username
    OR OLD.email IS DISTINCT FROM NEW.email
    OR OLD.password_hash IS DISTINCT FROM NEW.password_hash
    OR OLD.password_key_version IS DISTINCT FROM NEW.password_key_version
    OR OLD.status IS DISTINCT FROM NEW.status
)
EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS identity.roles (
    code varchar(40) PRIMARY KEY
        CONSTRAINT ck_roles_code_nonblank CHECK (length(btrim(code)) > 0),
    name varchar(80) NOT NULL
        CONSTRAINT ck_roles_name_nonblank CHECK (length(btrim(name)) > 0),
    description varchar(255) NOT NULL DEFAULT '',
    is_system boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS identity.permissions (
    code varchar(80) PRIMARY KEY
        CONSTRAINT ck_permissions_code_nonblank CHECK (length(btrim(code)) > 0),
    description varchar(255) NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS identity.role_permissions (
    role_code varchar(40) NOT NULL,        -- 逻辑外键 -> identity.roles.code
    permission_code varchar(80) NOT NULL,  -- 逻辑外键 -> identity.permissions.code
    PRIMARY KEY (role_code, permission_code)
);

CREATE TABLE IF NOT EXISTS identity.user_roles (
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    role_code varchar(40) NOT NULL,        -- 逻辑外键 -> identity.roles.code
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, role_code)
);
CREATE INDEX IF NOT EXISTS ix_user_roles_role ON identity.user_roles (role_code);

INSERT INTO identity.roles (code, name, description, is_system) VALUES
    ('admin', '管理员', '系统管理与服务治理角色（仅通过数据库或管理员分配）', true),
    ('user', '普通用户', '默认注册角色，可使用对话、知识库与个人设置', true)
ON CONFLICT (code) DO NOTHING;

INSERT INTO identity.permissions (code, description) VALUES
    ('console:access', '访问系统管理控制台'),
    ('console:analytics:read', '查看系统数据大屏与运行统计'),
    ('console:users:read', '查看全站用户列表与密码查看（SEC-02）'),
    ('console:users:write', '启用/禁用用户账号、重置密码与强制下线会话'),
    ('console:users:assign_roles', '为用户分配或收回角色'),
    ('console:roles:read', '查看角色清单与权限矩阵'),
    ('console:roles:write', '新建、编辑、删除自定义角色及权限绑定'),
    ('console:apis:read', '查看受控接口开关状态'),
    ('console:apis:write', '修改受控接口开关与联动服务'),
    ('console:mail:read', '查看发信邮箱池配置'),
    ('console:mail:write', '新建、编辑、测试与删除发信邮箱'),
    ('console:prompts:write', '管理系统提示词模板'),
    ('console:announcements:read', '查看全部系统公告（含草稿）'),
    ('console:announcements:write', '新建、编辑、发布/下线与删除系统公告'),
    ('system:settings:write', '修改全局服务治理设置')
ON CONFLICT (code) DO NOTHING;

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
    ('admin', 'console:mail:read'),
    ('admin', 'console:mail:write'),
    ('admin', 'console:prompts:write'),
    ('admin', 'console:announcements:read'),
    ('admin', 'console:announcements:write'),
    ('admin', 'system:settings:write')
ON CONFLICT (role_code, permission_code) DO NOTHING;

CREATE TABLE IF NOT EXISTS identity.sessions (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    ip_address inet,
    user_agent text,
    last_seen_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    revoked_at timestamptz,
    CONSTRAINT ck_sessions_expires_after_created CHECK (expires_at > created_at)
);
CREATE INDEX IF NOT EXISTS ix_sessions_owner ON identity.sessions (user_id);
CREATE INDEX IF NOT EXISTS ix_sessions_expires_at ON identity.sessions (expires_at);
CREATE INDEX IF NOT EXISTS ix_sessions_owner_active_expires
    ON identity.sessions (user_id, expires_at DESC) WHERE revoked_at IS NULL;
CREATE INDEX IF NOT EXISTS ix_sessions_revoked_at
    ON identity.sessions (revoked_at) WHERE revoked_at IS NOT NULL;

CREATE TABLE IF NOT EXISTS identity.refresh_tokens (
    token_hash bytea PRIMARY KEY,
    session_id uuid NOT NULL,              -- 逻辑外键 -> identity.sessions.id
    issued_at timestamptz NOT NULL DEFAULT now(),
    used_at timestamptz
);
CREATE INDEX IF NOT EXISTS ix_refresh_tokens_session ON identity.refresh_tokens (session_id);
CREATE INDEX IF NOT EXISTS ix_refresh_tokens_used_at
    ON identity.refresh_tokens (used_at) WHERE used_at IS NOT NULL;

CREATE TABLE IF NOT EXISTS identity.voice_profiles (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    model_id text NOT NULL,                -- 逻辑外键 -> model_catalog.models.id
    name varchar(80) NOT NULL CHECK (length(btrim(name)) > 0),
    upstream_voice_id text NOT NULL CHECK (length(btrim(upstream_voice_id)) > 0),
    ref_audio_uri text,                    -- MinIO 参考音频 URI
    speaker_embedding_uri text,            -- MinIO 预编码声纹特征 URI
    status varchar(16) NOT NULL CHECK (status IN ('pending', 'ready', 'failed')),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS ix_voice_profiles_owner ON identity.voice_profiles (user_id, created_at DESC);
CREATE INDEX IF NOT EXISTS ix_voice_profiles_owner_model ON identity.voice_profiles (user_id, model_id);

DROP TRIGGER IF EXISTS trg_voice_profiles_touch_updated_at ON identity.voice_profiles;
CREATE TRIGGER trg_voice_profiles_touch_updated_at
BEFORE UPDATE ON identity.voice_profiles
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS identity.user_pstn_personas (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id bigint NOT NULL,                               -- 逻辑外键 -> identity.users.id
    name varchar(64) NOT NULL DEFAULT '默认分身'
        CONSTRAINT ck_user_pstn_personas_name_nonblank CHECK (length(btrim(name)) > 0),
    self_name varchar(64) NOT NULL DEFAULT '',             -- 对外自称（如：王先生 / 小王）
    speaking_style varchar(120) NOT NULL DEFAULT '',       -- 说话风格（如：随和简洁、少用客套话）
    background text NOT NULL DEFAULT '',                   -- 个人背景与常用事实（自由文本）
    default_voice_id varchar(120) NOT NULL DEFAULT '',     -- 可选：该分身默认音色 ID
    default_speed numeric(4,2) NOT NULL DEFAULT 1.00
        CONSTRAINT ck_user_pstn_personas_speed CHECK (default_speed >= 0.50 AND default_speed <= 2.00),
    is_default boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS ix_user_pstn_personas_user
    ON identity.user_pstn_personas (user_id, is_default DESC, updated_at DESC);
CREATE UNIQUE INDEX IF NOT EXISTS ux_user_pstn_personas_default
    ON identity.user_pstn_personas (user_id)
    WHERE is_default = true;

DROP TRIGGER IF EXISTS trg_user_pstn_personas_touch_updated_at ON identity.user_pstn_personas;
CREATE TRIGGER trg_user_pstn_personas_touch_updated_at
BEFORE UPDATE ON identity.user_pstn_personas
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS identity.pstn_contacts (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id bigint NOT NULL,                               -- 逻辑外键 -> identity.users.id
    display_name varchar(80) NOT NULL
        CONSTRAINT ck_pstn_contacts_name_nonblank CHECK (length(btrim(display_name)) > 0),
    phone_number varchar(32) NOT NULL
        CONSTRAINT ck_pstn_contacts_phone_nonblank CHECK (length(btrim(phone_number)) > 0),
    relationship varchar(40) NOT NULL DEFAULT '',          -- 关系标签（自由填写）
    preferred_persona_id uuid,                             -- 逻辑外键 -> identity.user_pstn_personas.id
    notes text NOT NULL DEFAULT '',                        -- 针对此人的专属备注
    call_count integer NOT NULL DEFAULT 0 CHECK (call_count >= 0),
    last_called_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS ux_pstn_contacts_user_phone
    ON identity.pstn_contacts (user_id, phone_number);
CREATE INDEX IF NOT EXISTS ix_pstn_contacts_user_recent
    ON identity.pstn_contacts (user_id, last_called_at DESC NULLS LAST, updated_at DESC);

DROP TRIGGER IF EXISTS trg_pstn_contacts_touch_updated_at ON identity.pstn_contacts;
CREATE TRIGGER trg_pstn_contacts_touch_updated_at
BEFORE UPDATE ON identity.pstn_contacts
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS identity.pstn_call_templates (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id bigint NOT NULL,                               -- 逻辑外键 -> identity.users.id
    title varchar(80) NOT NULL
        CONSTRAINT ck_pstn_call_templates_title_nonblank CHECK (length(btrim(title)) > 0),
    objective_template text NOT NULL
        CONSTRAINT ck_pstn_call_templates_obj_nonblank CHECK (length(btrim(objective_template)) > 0),
    opening_line_template text NOT NULL DEFAULT '',
    extra_context text NOT NULL DEFAULT '',
    persona_id uuid,                                       -- 逻辑外键 -> identity.user_pstn_personas.id
    sort_order integer NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS ix_pstn_call_templates_user
    ON identity.pstn_call_templates (user_id, sort_order ASC, updated_at DESC);

DROP TRIGGER IF EXISTS trg_pstn_call_templates_touch_updated_at ON identity.pstn_call_templates;
CREATE TRIGGER trg_pstn_call_templates_touch_updated_at
BEFORE UPDATE ON identity.pstn_call_templates
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

-- =============================================================================
-- 2. conversation Schema（明文消息 + 工具调用 + HITL，无 LangGraph Checkpoint 表）
-- =============================================================================

CREATE TABLE IF NOT EXISTS conversation.threads (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    title varchar(200) NOT NULL DEFAULT '新会话'
        CONSTRAINT ck_threads_title_nonblank CHECK (length(btrim(title)) > 0),
    title_source varchar(20) NOT NULL DEFAULT 'default'
        CONSTRAINT ck_threads_title_source CHECK (title_source IN ('default', 'auto', 'user')),
    pinned_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS ix_threads_owner_pin_activity
    ON conversation.threads (user_id, pinned_at DESC NULLS LAST, updated_at DESC);

DROP TRIGGER IF EXISTS trg_threads_touch_updated_at ON conversation.threads;
CREATE TRIGGER trg_threads_touch_updated_at
BEFORE UPDATE ON conversation.threads
FOR EACH ROW
WHEN (
    OLD.title IS DISTINCT FROM NEW.title
    OR OLD.title_source IS DISTINCT FROM NEW.title_source
)
EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS conversation.run_attempts (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    thread_id uuid NOT NULL,               -- 逻辑外键 -> conversation.threads.id
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    agent_version text NOT NULL DEFAULT 'v2',
    operation varchar(16) NOT NULL CHECK (operation IN ('start', 'resume')),
    status varchar(16) NOT NULL CHECK (status IN ('running', 'completed', 'interrupted', 'cancelled', 'error')),
    error_code varchar(64),
    error_message varchar(1000),
    created_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz,
    CONSTRAINT ck_run_attempts_finished_consistency CHECK ((status = 'running') = (finished_at IS NULL)),
    CONSTRAINT ck_run_attempts_finished_after_created CHECK (finished_at IS NULL OR finished_at >= created_at)
);
CREATE INDEX IF NOT EXISTS ix_run_attempts_thread_time ON conversation.run_attempts (thread_id, created_at);
CREATE INDEX IF NOT EXISTS ix_run_attempts_user_created ON conversation.run_attempts (user_id, created_at DESC);
CREATE INDEX IF NOT EXISTS ix_run_attempts_running_created
    ON conversation.run_attempts (created_at) WHERE status = 'running';

CREATE TABLE IF NOT EXISTS conversation.messages (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    thread_id uuid NOT NULL,               -- 逻辑外键 -> conversation.threads.id
    run_id uuid,                           -- 逻辑外键 -> conversation.run_attempts.id
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    seq bigint NOT NULL DEFAULT 0 CHECK (seq >= 0),
    role varchar(20) NOT NULL
        CONSTRAINT ck_messages_role CHECK (role IN ('system', 'user', 'assistant', 'tool')),
    content text NOT NULL DEFAULT '',
    reasoning_content text,
    model_id text,                         -- 逻辑外键 -> model_catalog.models.id
    metadata jsonb NOT NULL DEFAULT '{}'::jsonb
        CONSTRAINT ck_messages_metadata_object CHECK (jsonb_typeof(metadata) = 'object'),
    compliance_status varchar(20) NOT NULL DEFAULT 'pending'
        CONSTRAINT ck_messages_compliance_status CHECK (compliance_status IN ('pending', 'passed', 'flagged', 'blocked')),
    compliance_reason varchar(500),
    compliance_checked_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS ix_messages_thread_seq ON conversation.messages (thread_id, seq ASC, created_at ASC);
CREATE INDEX IF NOT EXISTS ix_messages_run ON conversation.messages (run_id);
CREATE INDEX IF NOT EXISTS ix_messages_compliance_pending
    ON conversation.messages (compliance_status, created_at)
    WHERE compliance_status IN ('pending', 'flagged');

DROP TRIGGER IF EXISTS trg_messages_touch_updated_at ON conversation.messages;
CREATE TRIGGER trg_messages_touch_updated_at
BEFORE UPDATE ON conversation.messages
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS conversation.tool_calls (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    thread_id uuid NOT NULL,               -- 逻辑外键 -> conversation.threads.id
    run_id uuid,                           -- 逻辑外键 -> conversation.run_attempts.id
    message_id uuid,                       -- 逻辑外键 -> conversation.messages.id
    call_id varchar(120) NOT NULL,
    tool_name varchar(120) NOT NULL
        CONSTRAINT ck_tool_calls_name_nonblank CHECK (length(btrim(tool_name)) > 0),
    arguments jsonb NOT NULL DEFAULT '{}'::jsonb,
    result jsonb,
    status varchar(20) NOT NULL DEFAULT 'pending'
        CONSTRAINT ck_tool_calls_status CHECK (status IN ('pending', 'running', 'succeeded', 'failed', 'cancelled')),
    error_message varchar(1000),
    started_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS ix_tool_calls_thread_created ON conversation.tool_calls (thread_id, created_at ASC);
CREATE INDEX IF NOT EXISTS ix_tool_calls_message ON conversation.tool_calls (message_id);

CREATE TABLE IF NOT EXISTS conversation.hitl_requests (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    thread_id uuid NOT NULL,               -- 逻辑外键 -> conversation.threads.id
    run_id uuid,                           -- 逻辑外键 -> conversation.run_attempts.id
    message_id uuid,                       -- 逻辑外键 -> conversation.messages.id
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    action_type varchar(64) NOT NULL
        CONSTRAINT ck_hitl_action_type_nonblank CHECK (length(btrim(action_type)) > 0),
    payload jsonb NOT NULL DEFAULT '{}'::jsonb
        CONSTRAINT ck_hitl_payload_object CHECK (jsonb_typeof(payload) = 'object'),
    status varchar(20) NOT NULL DEFAULT 'pending'
        CONSTRAINT ck_hitl_status CHECK (status IN ('pending', 'approved', 'rejected', 'expired')),
    compliance_status varchar(20) NOT NULL DEFAULT 'pending'
        CONSTRAINT ck_hitl_compliance_status CHECK (compliance_status IN ('pending', 'passed', 'flagged', 'blocked')),
    compliance_reason varchar(500),
    decision_by bigint,                    -- 逻辑外键 -> identity.users.id
    decision_note varchar(500),
    decided_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS ix_hitl_thread_created ON conversation.hitl_requests (thread_id, created_at DESC);
CREATE INDEX IF NOT EXISTS ix_hitl_user_pending
    ON conversation.hitl_requests (user_id, created_at DESC) WHERE status = 'pending';

DROP TRIGGER IF EXISTS trg_hitl_requests_touch_updated_at ON conversation.hitl_requests;
CREATE TRIGGER trg_hitl_requests_touch_updated_at
BEFORE UPDATE ON conversation.hitl_requests
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS conversation.pstn_calls (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    proposal_id varchar(80) NOT NULL UNIQUE,               -- 外呼确认单 ID（重启不丢）
    call_id varchar(80) UNIQUE,                            -- 发起拨号后分配的外部 call_id
    user_id bigint NOT NULL,                               -- 逻辑外键 -> identity.users.id
    thread_id uuid,                                        -- 逻辑外键 -> conversation.threads.id
    persona_id uuid,                                       -- 逻辑外键 -> identity.user_pstn_personas.id
    contact_id uuid,                                       -- 逻辑外键 -> identity.pstn_contacts.id
    room_name varchar(120) NOT NULL DEFAULT '',
    driver_kind varchar(32) NOT NULL DEFAULT '',
    phone_number varchar(32) NOT NULL,
    contact_name varchar(80) NOT NULL DEFAULT '',
    objective text NOT NULL,
    extra_context text NOT NULL DEFAULT '',
    opening_line text NOT NULL DEFAULT '',
    opening_line_source varchar(16) NOT NULL DEFAULT 'template'
        CONSTRAINT ck_pstn_calls_opening_source CHECK (opening_line_source IN ('user', 'llm', 'template')),
    voice_id varchar(120) NOT NULL DEFAULT '',
    speech_speed numeric(4,2) NOT NULL DEFAULT 1.00
        CONSTRAINT ck_pstn_calls_speed CHECK (speech_speed >= 0.50 AND speech_speed <= 2.00),
    status varchar(24) NOT NULL DEFAULT 'prepared'
        CONSTRAINT ck_pstn_calls_status CHECK (
            status IN ('prepared', 'expired', 'cancelled', 'dialing', 'ringing', 'active', 'human_takeover', 'ended', 'failed')
        ),
    end_reason varchar(64) NOT NULL DEFAULT '',
    system_prompt_snapshot text NOT NULL DEFAULT '',
    summary text NOT NULL DEFAULT '',
    dtmf_history varchar(64) NOT NULL DEFAULT '',
    human_takeover_used boolean NOT NULL DEFAULT false,
    turn_count integer NOT NULL DEFAULT 0 CHECK (turn_count >= 0),
    duration_ms bigint NOT NULL DEFAULT 0 CHECK (duration_ms >= 0),
    recording_status varchar(16) NOT NULL DEFAULT 'none',
    recording_object_key varchar(256) NOT NULL DEFAULT '',
    recording_mime varchar(64) NOT NULL DEFAULT '',
    recording_duration_ms bigint NOT NULL DEFAULT 0 CHECK (recording_duration_ms >= 0),
    recording_size_bytes bigint NOT NULL DEFAULT 0 CHECK (recording_size_bytes >= 0),
    expires_at timestamptz,
    started_at timestamptz,
    answered_at timestamptz,
    ended_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS ix_pstn_calls_user_created
    ON conversation.pstn_calls (user_id, created_at DESC);
CREATE INDEX IF NOT EXISTS ix_pstn_calls_user_status
    ON conversation.pstn_calls (user_id, status, updated_at DESC);
CREATE INDEX IF NOT EXISTS ix_pstn_calls_thread
    ON conversation.pstn_calls (thread_id)
    WHERE thread_id IS NOT NULL;

DROP TRIGGER IF EXISTS trg_pstn_calls_touch_updated_at ON conversation.pstn_calls;
CREATE TRIGGER trg_pstn_calls_touch_updated_at
BEFORE UPDATE ON conversation.pstn_calls
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS conversation.pstn_call_events (
    id bigserial PRIMARY KEY,
    call_record_id uuid NOT NULL,                          -- 逻辑外键 -> conversation.pstn_calls.id
    seq integer NOT NULL CHECK (seq >= 1),
    event_type varchar(24) NOT NULL
        CONSTRAINT ck_pstn_call_events_type CHECK (
            event_type IN ('remote_asr', 'ai_utterance', 'whisper_hint', 'dtmf', 'takeover', 'state_change')
        ),
    speaker varchar(16) NOT NULL DEFAULT 'system'
        CONSTRAINT ck_pstn_call_events_speaker CHECK (speaker IN ('remote', 'ai', 'owner', 'system')),
    content text NOT NULL DEFAULT '',
    metadata jsonb NOT NULL DEFAULT '{}'::jsonb,
    offset_ms integer NOT NULL DEFAULT 0 CHECK (offset_ms >= 0),
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS ux_pstn_call_events_call_seq
    ON conversation.pstn_call_events (call_record_id, seq);
CREATE INDEX IF NOT EXISTS ix_pstn_call_events_call_type
    ON conversation.pstn_call_events (call_record_id, event_type, seq);

-- =============================================================================
-- 3. model_catalog Schema
-- =============================================================================

CREATE TABLE IF NOT EXISTS model_catalog.platforms (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    name text NOT NULL CHECK (length(btrim(name)) > 0),
    provider text NOT NULL CHECK (provider IN ('ollama', 'dashscope', 'openai', 'deepseek', 'custom')),
    base_url text CONSTRAINT ck_platforms_base_url_nonblank CHECK (base_url IS NULL OR length(btrim(base_url)) > 0),
    api_key_ciphertext bytea,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS ix_platforms_owner_name ON model_catalog.platforms (user_id, name, id);

DROP TRIGGER IF EXISTS trg_platforms_touch_updated_at ON model_catalog.platforms;
CREATE TRIGGER trg_platforms_touch_updated_at
BEFORE UPDATE ON model_catalog.platforms
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS model_catalog.models (
    id text PRIMARY KEY DEFAULT gen_random_uuid()::text,
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    catalog_id uuid NOT NULL UNIQUE DEFAULT gen_random_uuid(),
    display_name text NOT NULL CONSTRAINT ck_models_display_name_nonblank CHECK (length(btrim(display_name)) > 0),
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
    quota_unit text CONSTRAINT ck_models_quota_unit CHECK (quota_unit IS NULL OR quota_unit IN ('tokens', 'chars', 'seconds', 'calls')),
    quota_reset_policy text CONSTRAINT ck_models_quota_reset_policy CHECK (quota_reset_policy IS NULL OR quota_reset_policy IN ('once', 'monthly')),
    quota_expires_at timestamptz,
    quota_exhausted boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT ck_models_embedding_dims CHECK ((kind = 'embedding') = (dimensions IS NOT NULL)),
    CONSTRAINT ck_models_chat_params CHECK (kind = 'chat' OR (temperature IS NULL AND max_tokens IS NULL AND NOT disable_thinking))
);
CREATE INDEX IF NOT EXISTS ix_models_platform ON model_catalog.models (platform_id);
CREATE UNIQUE INDEX IF NOT EXISTS ux_models_owner_platform_upstream_lower
    ON model_catalog.models (user_id, platform_id, lower(upstream_name));
CREATE INDEX IF NOT EXISTS ix_models_owner_kind_id ON model_catalog.models (user_id, kind, id);

DROP TRIGGER IF EXISTS trg_models_touch_updated_at ON model_catalog.models;
CREATE TRIGGER trg_models_touch_updated_at
BEFORE UPDATE ON model_catalog.models
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS model_catalog.role_bindings (
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    role text NOT NULL CONSTRAINT ck_role_bindings_role CHECK (
        role IN ('router', 'chitchat', 'normal', 'reviewer', 'query_expansion', 'embedding', 'rerank', 'document_repair', 'chunking_advisor')
    ),
    model_id text NOT NULL,                -- 逻辑外键 -> model_catalog.models.id
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, role)
);
CREATE INDEX IF NOT EXISTS ix_role_bindings_owner_model ON model_catalog.role_bindings (user_id, model_id);

DROP TRIGGER IF EXISTS trg_role_bindings_touch_updated_at ON model_catalog.role_bindings;
CREATE TRIGGER trg_role_bindings_touch_updated_at
BEFORE UPDATE ON model_catalog.role_bindings
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS model_catalog.revision (
    user_id bigint PRIMARY KEY,            -- 逻辑外键 -> identity.users.id
    version bigint NOT NULL DEFAULT 0 CONSTRAINT ck_revision_version_nonneg CHECK (version >= 0),
    updated_at timestamptz NOT NULL DEFAULT now()
);

DROP TRIGGER IF EXISTS trg_revision_touch_updated_at ON model_catalog.revision;
CREATE TRIGGER trg_revision_touch_updated_at
BEFORE UPDATE ON model_catalog.revision
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

CREATE OR REPLACE FUNCTION model_catalog.initialize_account() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO model_catalog.revision (user_id) VALUES (NEW.id) ON CONFLICT (user_id) DO NOTHING;
    RETURN NEW;
END;
$$;

DROP TRIGGER IF EXISTS initialize_model_catalog ON identity.users;
CREATE TRIGGER initialize_model_catalog
AFTER INSERT ON identity.users
FOR EACH ROW EXECUTE FUNCTION model_catalog.initialize_account();

-- =============================================================================
-- 4. knowledge Schema
-- =============================================================================

CREATE TABLE IF NOT EXISTS knowledge.user_settings (
    user_id bigint PRIMARY KEY,            -- 逻辑外键 -> identity.users.id
    mineru_token_ciphertext bytea,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

DROP TRIGGER IF EXISTS trg_user_settings_touch_updated_at ON knowledge.user_settings;
CREATE TRIGGER trg_user_settings_touch_updated_at
BEFORE UPDATE ON knowledge.user_settings
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS knowledge.bases (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    name varchar(120) NOT NULL CONSTRAINT ck_bases_name_nonblank CHECK (length(btrim(name)) > 0),
    description varchar(500) NOT NULL DEFAULT '',
    embedding_model text NOT NULL DEFAULT '',
    config jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(config) = 'object'),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    rerank_model text GENERATED ALWAYS AS (NULLIF(config->>'rerank_model', '')) STORED
);
CREATE INDEX IF NOT EXISTS ix_bases_owner_activity ON knowledge.bases (user_id, updated_at DESC);

DROP TRIGGER IF EXISTS trg_bases_touch_updated_at ON knowledge.bases;
CREATE TRIGGER trg_bases_touch_updated_at
BEFORE UPDATE ON knowledge.bases
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS knowledge.documents (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    kb_id uuid NOT NULL,                   -- 逻辑外键 -> knowledge.bases.id
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    file_name varchar(255) NOT NULL CONSTRAINT ck_documents_file_name_nonblank CHECK (length(btrim(file_name)) > 0),
    file_type varchar(30) NOT NULL CONSTRAINT ck_documents_file_type_nonblank CHECK (length(btrim(file_type)) > 0),
    size_bytes bigint NOT NULL CHECK (size_bytes > 0),
    storage_path text NOT NULL UNIQUE,
    enabled boolean NOT NULL DEFAULT true,
    status varchar(30) NOT NULL DEFAULT 'uploaded' CHECK (status IN ('uploaded', 'processing', 'ready', 'failed')),
    parent_chunks integer NOT NULL DEFAULT 0,
    child_chunks integer NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT ck_documents_chunks_ready CHECK (
        (status = 'ready' AND parent_chunks > 0 AND child_chunks > 0)
        OR (status <> 'ready' AND parent_chunks = 0 AND child_chunks = 0)
    )
);
CREATE INDEX IF NOT EXISTS ix_documents_base_time ON knowledge.documents (kb_id, created_at DESC);
CREATE INDEX IF NOT EXISTS ix_documents_owner_time ON knowledge.documents (user_id, created_at DESC);
CREATE INDEX IF NOT EXISTS ix_documents_owner_kb_ready
    ON knowledge.documents (user_id, kb_id) WHERE status = 'ready' AND enabled = true;

DROP TRIGGER IF EXISTS trg_documents_touch_updated_at ON knowledge.documents;
CREATE TRIGGER trg_documents_touch_updated_at
BEFORE UPDATE ON knowledge.documents
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS knowledge.ingestion_jobs (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    doc_id uuid NOT NULL,                  -- 逻辑外键 -> knowledge.documents.id
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    status varchar(16) NOT NULL DEFAULT 'queued'
        CHECK (status IN ('queued', 'parsing', 'indexing', 'succeeded', 'failed')),
    chunking jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(chunking) = 'object'),
    reuse_parent_chunks boolean NOT NULL DEFAULT false,
    embedding_model text NOT NULL CHECK (length(embedding_model) > 0),
    catalog_id uuid,
    lease_token uuid,
    lease_until timestamptz,
    error_message varchar(1000),
    queued_at timestamptz NOT NULL DEFAULT now(),
    started_at timestamptz,
    finished_at timestamptz,
    CONSTRAINT ck_ingestion_jobs_lease_pair CHECK ((lease_token IS NULL) = (lease_until IS NULL)),
    CONSTRAINT ck_ingestion_jobs_lease_active_only CHECK (status IN ('parsing', 'indexing') OR lease_token IS NULL)
);
CREATE INDEX IF NOT EXISTS ix_ingestion_jobs_doc_history ON knowledge.ingestion_jobs (doc_id, id DESC);
CREATE UNIQUE INDEX IF NOT EXISTS ux_ingestion_jobs_active_doc
    ON knowledge.ingestion_jobs (doc_id) WHERE status IN ('queued', 'parsing', 'indexing');

CREATE TABLE IF NOT EXISTS knowledge.parent_chunks (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    doc_id uuid NOT NULL,                  -- 逻辑外键 -> knowledge.documents.id
    chunk_index integer NOT NULL DEFAULT 0 CONSTRAINT ck_parent_chunks_index_nonneg CHECK (chunk_index >= 0),
    section_path text[] NOT NULL DEFAULT '{}',
    content text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS ux_parent_chunks_doc_index ON knowledge.parent_chunks (doc_id, chunk_index);

-- =============================================================================
-- 5. system Schema
-- =============================================================================

CREATE TABLE IF NOT EXISTS system.settings (
    key varchar(80) PRIMARY KEY CONSTRAINT ck_settings_key_nonblank CHECK (length(btrim(key)) > 0),
    value jsonb NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now(),
    updated_by bigint                      -- 逻辑外键 -> identity.users.id
);

DROP TRIGGER IF EXISTS trg_settings_touch_updated_at ON system.settings;
CREATE TRIGGER trg_settings_touch_updated_at
BEFORE UPDATE ON system.settings
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

INSERT INTO system.settings (key, value) VALUES
    ('registration_enabled', 'true'::jsonb)
ON CONFLICT (key) DO NOTHING;

CREATE TABLE IF NOT EXISTS system.system_prompts (
    key varchar(80) PRIMARY KEY CONSTRAINT ck_system_prompts_key_nonblank CHECK (length(btrim(key)) > 0),
    name varchar(120) NOT NULL CONSTRAINT ck_system_prompts_name_nonblank CHECK (length(btrim(name)) > 0),
    content text NOT NULL,
    version integer NOT NULL DEFAULT 1 CHECK (version >= 1),
    updated_by bigint,                     -- 逻辑外键 -> identity.users.id
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

DROP TRIGGER IF EXISTS trg_system_prompts_touch_updated_at ON system.system_prompts;
CREATE TRIGGER trg_system_prompts_touch_updated_at
BEFORE UPDATE ON system.system_prompts
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS system.announcements (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    title varchar(120) NOT NULL CHECK (length(btrim(title)) > 0),
    content text NOT NULL CHECK (length(btrim(content)) > 0),
    level varchar(16) NOT NULL DEFAULT 'info' CHECK (level IN ('info', 'warning', 'important')),
    published boolean NOT NULL DEFAULT false,
    created_by bigint,                     -- 逻辑外键 -> identity.users.id
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS ix_announcements_published_updated
    ON system.announcements (published, updated_at DESC);

DROP TRIGGER IF EXISTS trg_announcements_touch_updated_at ON system.announcements;
CREATE TRIGGER trg_announcements_touch_updated_at
BEFORE UPDATE ON system.announcements
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS system.app_releases (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    platform varchar(32) NOT NULL DEFAULT 'android' CHECK (platform IN ('android')),
    version varchar(64) NOT NULL CHECK (length(btrim(version)) > 0),
    version_code integer NOT NULL CHECK (version_code > 0),
    download_url text NOT NULL CHECK (download_url LIKE 'https://%'),
    sha256 varchar(64),
    release_notes text NOT NULL DEFAULT '',
    mandatory boolean NOT NULL DEFAULT false,
    published_at timestamptz NOT NULL DEFAULT now(),
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS ux_app_releases_platform_version_code
    ON system.app_releases (platform, version_code);
CREATE INDEX IF NOT EXISTS ix_app_releases_platform_latest
    ON system.app_releases (platform, version_code DESC, published_at DESC);

CREATE TABLE IF NOT EXISTS system.mail_accounts (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name varchar(80) NOT NULL CHECK (length(btrim(name)) > 0),
    smtp_host varchar(255) NOT NULL CHECK (length(btrim(smtp_host)) > 0),
    smtp_port integer NOT NULL CHECK (smtp_port BETWEEN 1 AND 65535),
    use_tls boolean NOT NULL DEFAULT true,
    username varchar(255) NOT NULL CHECK (length(btrim(username)) > 0),
    password_ciphertext bytea NOT NULL,
    from_email varchar(255) NOT NULL
        CHECK (length(btrim(from_email)) > 0)
        CONSTRAINT ck_mail_accounts_from_email_lowercase CHECK (from_email = lower(from_email)),
    from_name varchar(120) NOT NULL DEFAULT 'Universal Agent',
    enabled boolean NOT NULL DEFAULT true,
    priority integer NOT NULL DEFAULT 100 CHECK (priority BETWEEN 0 AND 10000),
    last_used_at timestamptz,
    last_error varchar(500),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS ix_mail_accounts_dispatch
    ON system.mail_accounts (enabled, priority ASC, last_used_at ASC NULLS FIRST);

DROP TRIGGER IF EXISTS trg_mail_accounts_touch_updated_at ON system.mail_accounts;
CREATE TRIGGER trg_mail_accounts_touch_updated_at
BEFORE UPDATE ON system.mail_accounts
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS system.daily_metrics (
    metric_date date PRIMARY KEY,
    active_users integer NOT NULL DEFAULT 0 CHECK (active_users >= 0),
    new_users integer NOT NULL DEFAULT 0 CHECK (new_users >= 0),
    chat_runs integer NOT NULL DEFAULT 0 CHECK (chat_runs >= 0),
    chat_runs_completed integer NOT NULL DEFAULT 0 CHECK (chat_runs_completed >= 0),
    chat_runs_failed integer NOT NULL DEFAULT 0 CHECK (chat_runs_failed >= 0),
    documents_uploaded integer NOT NULL DEFAULT 0 CHECK (documents_uploaded >= 0),
    mail_sent integer NOT NULL DEFAULT 0 CHECK (mail_sent >= 0),
    mail_failed integer NOT NULL DEFAULT 0 CHECK (mail_failed >= 0),
    api_requests bigint NOT NULL DEFAULT 0 CHECK (api_requests >= 0),
    updated_at timestamptz NOT NULL DEFAULT now()
);

DROP TRIGGER IF EXISTS trg_daily_metrics_touch_updated_at ON system.daily_metrics;
CREATE TRIGGER trg_daily_metrics_touch_updated_at
BEFORE UPDATE ON system.daily_metrics
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS system.schema_migrations (
    version varchar(120) PRIMARY KEY,
    checksum varchar(64) NOT NULL,
    applied_at timestamptz NOT NULL DEFAULT now()
);

-- =============================================================================
-- 6. infra Schema（Transactional Outbox + 消费幂等去重表）
-- =============================================================================

CREATE TABLE IF NOT EXISTS infra.outbox_events (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    event_key text NOT NULL UNIQUE,
    routing_key text NOT NULL,
    payload jsonb NOT NULL,
    status text NOT NULL DEFAULT 'pending'
        CONSTRAINT ck_outbox_events_status CHECK (status IN ('pending', 'processing', 'published', 'failed')),
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    last_error text,
    available_at timestamptz NOT NULL DEFAULT now(),
    locked_until timestamptz,
    published_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_outbox_pending
    ON infra.outbox_events (available_at) WHERE status = 'pending';
CREATE INDEX IF NOT EXISTS idx_outbox_published_at
    ON infra.outbox_events (published_at) WHERE status = 'published';
CREATE INDEX IF NOT EXISTS idx_outbox_processing_lease
    ON infra.outbox_events (locked_until) WHERE status = 'processing';

CREATE TABLE IF NOT EXISTS infra.consumed_events (
    consumer text NOT NULL,
    event_key text NOT NULL,
    status text NOT NULL DEFAULT 'completed'
        CONSTRAINT ck_consumed_events_status CHECK (status IN ('processing', 'completed')),
    lease_until timestamptz,
    processed_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT pk_consumed_events PRIMARY KEY (consumer, event_key)
);
CREATE INDEX IF NOT EXISTS idx_consumed_processed_at
    ON infra.consumed_events (processed_at);

-- =============================================================================
-- 7. memory Schema（长期记忆与提炼作业）
-- =============================================================================

CREATE TABLE IF NOT EXISTS memory.entries (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    thread_id uuid,                        -- 逻辑外键 -> conversation.threads.id
    source_message_id uuid,                -- 逻辑外键 -> conversation.messages.id
    category varchar(40) NOT NULL DEFAULT 'fact'
        CONSTRAINT ck_memory_entries_category CHECK (category IN ('profile', 'preference', 'fact', 'project', 'instruction')),
    content text NOT NULL CONSTRAINT ck_memory_entries_content_nonblank CHECK (length(btrim(content)) > 0),
    importance real NOT NULL DEFAULT 0.5 CHECK (importance >= 0 AND importance <= 1),
    milvus_id varchar(128),
    status varchar(20) NOT NULL DEFAULT 'active'
        CONSTRAINT ck_memory_entries_status CHECK (status IN ('active', 'archived', 'deleted')),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS ix_memory_entries_owner_status
    ON memory.entries (user_id, status, updated_at DESC);
CREATE INDEX IF NOT EXISTS ix_memory_entries_thread
    ON memory.entries (thread_id) WHERE thread_id IS NOT NULL;

DROP TRIGGER IF EXISTS trg_memory_entries_touch_updated_at ON memory.entries;
CREATE TRIGGER trg_memory_entries_touch_updated_at
BEFORE UPDATE ON memory.entries
FOR EACH ROW EXECUTE FUNCTION system.touch_updated_at();

CREATE TABLE IF NOT EXISTS memory.extraction_jobs (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id bigint NOT NULL,               -- 逻辑外键 -> identity.users.id
    thread_id uuid NOT NULL,               -- 逻辑外键 -> conversation.threads.id
    message_id uuid NOT NULL,              -- 逻辑外键 -> conversation.messages.id
    status varchar(20) NOT NULL DEFAULT 'queued'
        CONSTRAINT ck_memory_extraction_status CHECK (status IN ('queued', 'running', 'succeeded', 'failed')),
    extracted_count integer NOT NULL DEFAULT 0 CHECK (extracted_count >= 0),
    error_message varchar(1000),
    created_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz
);
CREATE INDEX IF NOT EXISTS ix_memory_extraction_jobs_thread
    ON memory.extraction_jobs (thread_id, id DESC);

COMMIT;
