-- 为 conversation.threads 增加置顶时间戳列与置顶优先排序索引。

ALTER TABLE conversation.threads
    ADD COLUMN IF NOT EXISTS pinned_at timestamptz;

CREATE INDEX IF NOT EXISTS ix_threads_owner_pin_activity
    ON conversation.threads (user_id, pinned_at DESC NULLS LAST, updated_at DESC);
