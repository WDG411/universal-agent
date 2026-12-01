-- 为独立 Worker 增加入库租约和持久化索引代际。
BEGIN;  -- 原子部署所有列和索引。
ALTER TABLE knowledge.ingestion_jobs  -- 保留原历史尝试及模型归属。
    ADD COLUMN IF NOT EXISTS catalog_id uuid,  -- 固定任务的索引代际。
    ADD COLUMN IF NOT EXISTS lease_token uuid,  -- 标记当前领取者，阻止过期 Worker 回写。
    ADD COLUMN IF NOT EXISTS lease_until timestamptz;  -- 用数据库时钟判定何时可重领。
CREATE INDEX IF NOT EXISTS ix_ingestion_jobs_lease  -- 只扫描尚未结束的任务。
    ON knowledge.ingestion_jobs (lease_until, queued_at, id)  -- 结合失效时间和入队顺序领取任务。
    WHERE status IN ('queued', 'parsing', 'indexing');  -- 排除成功和失败历史。
COMMIT;  -- 保存 Worker 新结构。
