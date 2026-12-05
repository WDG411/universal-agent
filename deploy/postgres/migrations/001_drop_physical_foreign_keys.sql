-- 001_drop_physical_foreign_keys.sql
-- 将已有 PostgreSQL 实例全库对齐至「逻辑外键规范」：
-- 幂等移除业务 Schema（identity / conversation / model_catalog / knowledge / system）下的全部物理外键约束，
-- 保留全部数据、主键、唯一约束、CHECK 约束与查询索引。

DO $$
DECLARE
    fk_record RECORD;
BEGIN
    FOR fk_record IN
        SELECT
            n.nspname AS schema_name,
            c.relname AS table_name,
            con.conname AS constraint_name
        FROM pg_constraint con
        JOIN pg_class c ON c.oid = con.conrelid
        JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE con.contype = 'f'
          AND n.nspname IN ('identity', 'conversation', 'model_catalog', 'knowledge', 'system')
    LOOP
        EXECUTE format(
            'ALTER TABLE %I.%I DROP CONSTRAINT IF EXISTS %I',
            fk_record.schema_name,
            fk_record.table_name,
            fk_record.constraint_name
        );
    END LOOP;
END $$;
