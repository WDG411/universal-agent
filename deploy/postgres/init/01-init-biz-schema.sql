-- 首次创建 PostgreSQL 数据卷时执行。由主键、外键、约束和索引表达业务所有权及最常用访问路径。

-- 业务域独立 Schema（与 LangGraph Checkpointer 的 agent Schema 隔离）
CREATE SCHEMA IF NOT EXISTS biz;

-- 用户表保存哈希与账号主状态。用户名唯一约束是并发注册的数据库保护。
CREATE TABLE IF NOT EXISTS biz.users (
    id BIGSERIAL PRIMARY KEY,
    username VARCHAR(80) NOT NULL UNIQUE,
    password_hash VARCHAR(255) NOT NULL,
    status VARCHAR(30) NOT NULL DEFAULT 'active',
    created_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- 会话 UUID 既是业务标识，也是 LangGraph 原有检查点键。标题来源区分默认、自动和手动。
CREATE TABLE IF NOT EXISTS biz.chat_threads (
    id UUID PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES biz.users(id) ON DELETE CASCADE,
    title VARCHAR(200) NOT NULL DEFAULT '新会话',
    title_source VARCHAR(20) NOT NULL DEFAULT 'default',
    created_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT chk_chat_threads_title_source CHECK (title_source IN ('default', 'auto', 'user'))
);

-- 会话导航先按用户限定，再按活跃时间倒序读取。
CREATE INDEX IF NOT EXISTS idx_chat_threads_user_updated
    ON biz.chat_threads(user_id, updated_at DESC);

-- 每次 SSE 发送或恢复形成独立尝试，与一轮会话的多次 HITL 相容。
CREATE TABLE IF NOT EXISTS biz.chat_run_attempts (
    id UUID PRIMARY KEY,
    thread_id UUID NOT NULL REFERENCES biz.chat_threads(id) ON DELETE CASCADE,
    agent_id VARCHAR NOT NULL,
    graph_version VARCHAR NOT NULL,
    operation VARCHAR(16) NOT NULL,
    status VARCHAR(16) NOT NULL,
    created_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP,
    finished_at TIMESTAMP WITH TIME ZONE,
    CONSTRAINT chk_run_attempt_status CHECK (status IN ('running', 'completed', 'interrupted', 'cancelled', 'error'))
);

-- 支持按会话和时间读取相应的执行记录。
CREATE INDEX IF NOT EXISTS idx_run_attempt_thread_started
    ON biz.chat_run_attempts(thread_id, created_at);

-- JSONB 配置一起保存分块、检索和向量索引绑定，知识库由用户拥有。
CREATE TABLE IF NOT EXISTS biz.knowledge_bases (
    id UUID PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES biz.users(id) ON DELETE CASCADE,
    name VARCHAR(120) NOT NULL,
    description VARCHAR(500) NOT NULL DEFAULT '',
    config JSONB NOT NULL,
    created_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- 按用户查找知识库列表，并使用更新时间组织显示。
CREATE INDEX IF NOT EXISTS idx_kb_user_updated
    ON biz.knowledge_bases(user_id, updated_at DESC);

-- 上传只创建草稿记录；确认入库后写入配置快照，Worker 后续补齐状态、错误和统计。
CREATE TABLE IF NOT EXISTS biz.knowledge_documents (
    id UUID PRIMARY KEY,
    kb_id UUID NOT NULL REFERENCES biz.knowledge_bases(id) ON DELETE CASCADE,
    user_id BIGINT NOT NULL REFERENCES biz.users(id) ON DELETE CASCADE,
    file_name VARCHAR(255) NOT NULL,
    file_type VARCHAR(30) NOT NULL,
    size_bytes BIGINT NOT NULL,
    storage_path TEXT NOT NULL,
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    status VARCHAR(30) NOT NULL DEFAULT 'uploaded',
    error_message TEXT,
    parent_chunks INT NOT NULL DEFAULT 0,
    child_chunks INT NOT NULL DEFAULT 0,
    ingest_config JSONB,
    ingest_stage VARCHAR(20),
    created_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT chk_kb_docs_status CHECK (status IN ('uploaded', 'processing', 'ready', 'failed'))
);

CREATE INDEX IF NOT EXISTS idx_kb_docs_kb
    ON biz.knowledge_documents(kb_id, created_at DESC);

-- 只索引已经入队的文档，后台领取时不用扫描纯草稿或已经结束的文档。
CREATE INDEX IF NOT EXISTS idx_kb_docs_pending
    ON biz.knowledge_documents(created_at, id) WHERE status = 'processing';

-- 父块保存原文和章节路径。Milvus 命中通过 parent_id 回表，再检查文档权限与启用状态。
CREATE TABLE IF NOT EXISTS biz.knowledge_parent_chunks (
    id UUID PRIMARY KEY,
    kb_id UUID NOT NULL REFERENCES biz.knowledge_bases(id) ON DELETE CASCADE,
    doc_id UUID NOT NULL REFERENCES biz.knowledge_documents(id) ON DELETE CASCADE,
    user_id BIGINT NOT NULL REFERENCES biz.users(id) ON DELETE CASCADE,
    file_name VARCHAR(255) NOT NULL,
    section_path TEXT[] NOT NULL DEFAULT '{}',
    content TEXT NOT NULL,
    created_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS idx_parent_chunks_kb
    ON biz.knowledge_parent_chunks(kb_id);

CREATE INDEX IF NOT EXISTS idx_parent_chunks_doc
    ON biz.knowledge_parent_chunks(doc_id);

COMMENT ON SCHEMA biz IS '业务域表结构（用户、会话元数据、知识库与父块等）';
COMMENT ON TABLE biz.users IS '系统用户账户';
COMMENT ON TABLE biz.chat_threads IS '用户会话元数据（id 同时作为 LangGraph thread_id）';
COMMENT ON TABLE biz.knowledge_bases IS '用户知识库集合与分块检索策略配置';
COMMENT ON TABLE biz.knowledge_documents IS '知识库文档元数据与索引状态';
COMMENT ON TABLE biz.knowledge_parent_chunks IS 'RAG 父语义块原文（Milvus 子块检索命中后按 parent_id 回表）';
