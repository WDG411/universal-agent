-- LangGraph Checkpointer 独立 Schema（由 AsyncPostgresSaver.setup() 自动建表）
CREATE SCHEMA IF NOT EXISTS agent;

COMMENT ON SCHEMA agent IS 'LangGraph Checkpointer 状态持久化 Schema';
