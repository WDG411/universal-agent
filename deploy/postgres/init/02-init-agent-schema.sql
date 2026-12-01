-- 准备独立的 agent Schema。具体检查点表和 SDK 内部迁移由后端启动时的 Checkpointer 完成。

-- LangGraph Checkpointer 独立 Schema（由 AsyncPostgresSaver.setup() 自动建表）
CREATE SCHEMA IF NOT EXISTS agent;

COMMENT ON SCHEMA agent IS 'LangGraph Checkpointer 状态持久化 Schema';
