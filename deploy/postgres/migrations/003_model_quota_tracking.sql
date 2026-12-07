-- 003: 为 model_catalog.models 扩展视觉模态（vision）及免费额度/已用额度追踪字段。
-- 幂等执行，全库严格保持逻辑外键规范。

ALTER TABLE model_catalog.models
    DROP CONSTRAINT IF EXISTS models_kind_check;

ALTER TABLE model_catalog.models
    ADD CONSTRAINT models_kind_check
    CHECK (kind IN ('chat', 'embedding', 'rerank', 'asr', 'tts', 'vision'));

ALTER TABLE model_catalog.models
    ADD COLUMN IF NOT EXISTS quota_total bigint CHECK (quota_total IS NULL OR quota_total >= 0),
    ADD COLUMN IF NOT EXISTS quota_used bigint NOT NULL DEFAULT 0 CHECK (quota_used >= 0),
    ADD COLUMN IF NOT EXISTS quota_unit text,
    ADD COLUMN IF NOT EXISTS quota_reset_policy text;
