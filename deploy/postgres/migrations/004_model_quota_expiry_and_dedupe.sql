-- 004: 补充模型免费额度到期时间与已用尽标记，并在数据库层清理历史重复模型后建立大小写不敏感唯一约束。
-- 幂等执行，全库严格保持逻辑外键规范。

ALTER TABLE model_catalog.models
    ADD COLUMN IF NOT EXISTS quota_expires_at timestamptz,
    ADD COLUMN IF NOT EXISTS quota_exhausted boolean NOT NULL DEFAULT false;

-- 清理同一用户、同一平台下仅大小写不同的历史重复模型行（保留最早/已配置条目）。
DELETE FROM model_catalog.models m
USING (
    SELECT id
    FROM (
        SELECT
            id,
            ROW_NUMBER() OVER (
                PARTITION BY user_id, platform_id, lower(upstream_name)
                ORDER BY (quota_total IS NOT NULL) DESC, updated_at ASC, id ASC
            ) AS rn
        FROM model_catalog.models
    ) ranked
    WHERE ranked.rn > 1
) dup
WHERE m.id = dup.id;

CREATE UNIQUE INDEX IF NOT EXISTS ux_models_owner_platform_upstream_lower
    ON model_catalog.models (user_id, platform_id, lower(upstream_name));
