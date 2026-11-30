-- 业务域独立 Schema（与 LangGraph Checkpointer 的 agent Schema 隔离）
CREATE SCHEMA IF NOT EXISTS biz;

CREATE TABLE IF NOT EXISTS biz.users (
    id BIGSERIAL PRIMARY KEY,
    username VARCHAR(80) NOT NULL UNIQUE,
    password_hash VARCHAR(255) NOT NULL,
    status VARCHAR(30) NOT NULL DEFAULT 'active',
    created_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS biz.chat_threads (
    id UUID PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES biz.users(id) ON DELETE CASCADE,
    title VARCHAR(200) NOT NULL DEFAULT '新会话',
    title_source VARCHAR(20) NOT NULL DEFAULT 'default',
    created_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT chk_chat_threads_title_source CHECK (title_source IN ('default', 'auto', 'user'))
);

CREATE INDEX IF NOT EXISTS idx_chat_threads_user_updated
    ON biz.chat_threads(user_id, updated_at DESC);

CREATE TABLE IF NOT EXISTS biz.knowledge_bases (
    id UUID PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES biz.users(id) ON DELETE CASCADE,
    name VARCHAR(120) NOT NULL,
    description VARCHAR(500) NOT NULL DEFAULT '',
    config JSONB NOT NULL,
    created_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS idx_kb_user_updated
    ON biz.knowledge_bases(user_id, updated_at DESC);

CREATE TABLE IF NOT EXISTS biz.knowledge_documents (
    id UUID PRIMARY KEY,
    kb_id UUID NOT NULL REFERENCES biz.knowledge_bases(id) ON DELETE CASCADE,
    user_id BIGINT NOT NULL REFERENCES biz.users(id) ON DELETE CASCADE,
    file_name VARCHAR(255) NOT NULL,
    file_type VARCHAR(30) NOT NULL,
    size_bytes BIGINT NOT NULL,
    storage_path TEXT NOT NULL,
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    status VARCHAR(30) NOT NULL DEFAULT 'processing',
    error_message TEXT,
    parent_chunks INT NOT NULL DEFAULT 0,
    child_chunks INT NOT NULL DEFAULT 0,
    ingest_config JSONB,
    ingest_stage VARCHAR(20),
    created_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMP WITH TIME ZONE NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT chk_kb_docs_status CHECK (status IN ('processing', 'ready', 'failed'))
);

CREATE INDEX IF NOT EXISTS idx_kb_docs_kb
    ON biz.knowledge_documents(kb_id, created_at DESC);

CREATE INDEX IF NOT EXISTS idx_kb_docs_pending
    ON biz.knowledge_documents(created_at, id) WHERE status = 'processing';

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
