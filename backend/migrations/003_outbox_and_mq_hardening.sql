-- Stage 1 Hardening: RabbitMQ + Transactional Outbox 生产级加固迁移
-- 遵循全库逻辑外键规范（绝不添加物理 FOREIGN KEY），全部语句幂等可重复执行。

CREATE SCHEMA IF NOT EXISTS infra;

-- 1. infra.outbox_events：新增租约列 locked_until，扩展 status 允许 'processing'，补充部分索引
ALTER TABLE infra.outbox_events
    ADD COLUMN IF NOT EXISTS locked_until TIMESTAMPTZ;

DO $$
DECLARE
    constraint_rec RECORD;
BEGIN
    FOR constraint_rec IN
        SELECT conname
        FROM pg_constraint
        WHERE conrelid = 'infra.outbox_events'::regclass
          AND contype = 'c'
          AND pg_get_constraintdef(oid) ILIKE '%status%'
    LOOP
        EXECUTE format('ALTER TABLE infra.outbox_events DROP CONSTRAINT IF EXISTS %I', constraint_rec.conname);
    END LOOP;

    ALTER TABLE infra.outbox_events
        ADD CONSTRAINT ck_outbox_events_status
        CHECK (status IN ('pending', 'processing', 'published', 'failed'));
END
$$;

CREATE INDEX IF NOT EXISTS idx_outbox_pending
    ON infra.outbox_events (available_at)
    WHERE status = 'pending';

CREATE INDEX IF NOT EXISTS idx_outbox_published_at
    ON infra.outbox_events (published_at)
    WHERE status = 'published';

CREATE INDEX IF NOT EXISTS idx_outbox_processing_lease
    ON infra.outbox_events (locked_until)
    WHERE status = 'processing';

-- 2. infra.consumed_events：迁移为复合主键 (consumer, event_key)，新增 status / lease_until 与清理索引
ALTER TABLE infra.consumed_events
    ADD COLUMN IF NOT EXISTS status TEXT NOT NULL DEFAULT 'completed';

ALTER TABLE infra.consumed_events
    ADD COLUMN IF NOT EXISTS lease_until TIMESTAMPTZ;

DO $$
DECLARE
    pk_name TEXT;
    pk_cols TEXT[];
    constraint_rec RECORD;
BEGIN
    SELECT c.conname,
           ARRAY(
               SELECT a.attname
               FROM unnest(c.conkey) WITH ORDINALITY AS k(attnum, ord)
               JOIN pg_attribute a
                 ON a.attrelid = c.conrelid AND a.attnum = k.attnum
               ORDER BY k.ord
           )
      INTO pk_name, pk_cols
      FROM pg_constraint c
     WHERE c.conrelid = 'infra.consumed_events'::regclass
       AND c.contype = 'p'
     LIMIT 1;

    IF pk_name IS NOT NULL AND pk_cols IS DISTINCT FROM ARRAY['consumer', 'event_key'] THEN
        EXECUTE format('ALTER TABLE infra.consumed_events DROP CONSTRAINT %I', pk_name);
        pk_name := NULL;
    END IF;

    IF pk_name IS NULL THEN
        ALTER TABLE infra.consumed_events
            ADD CONSTRAINT pk_consumed_events PRIMARY KEY (consumer, event_key);
    END IF;

    FOR constraint_rec IN
        SELECT conname
        FROM pg_constraint
        WHERE conrelid = 'infra.consumed_events'::regclass
          AND contype = 'c'
          AND pg_get_constraintdef(oid) ILIKE '%status%'
    LOOP
        EXECUTE format('ALTER TABLE infra.consumed_events DROP CONSTRAINT IF EXISTS %I', constraint_rec.conname);
    END LOOP;

    ALTER TABLE infra.consumed_events
        ADD CONSTRAINT ck_consumed_events_status
        CHECK (status IN ('processing', 'completed'));
END
$$;

CREATE INDEX IF NOT EXISTS idx_consumed_processed_at
    ON infra.consumed_events (processed_at);
