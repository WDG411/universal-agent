# PostgreSQL 增量迁移目录规范（v2 冻结基线）

本目录用于管理 **v2.0 冻结基线** 及其之后的所有数据库表结构与种子数据演进，配合根目录 `scripts/db_migrate.py` 和 `system.schema_migrations` 版本表使用。

> **基线冻结原则**：`deploy/postgres/init/01-schema.sql` 已冻结在 **v2.0**（已合并历史 `001`–`007` 全部变更及 2026-12-11 审计清理）。`001_v2_schema_cleanup.sql` 为 100% 幂等迁移，用于在已有 v1 线上库上自动追平 v2 并在全新 v2 空库上安全空操作。**自 `002_*.sql` 起，所有新增变更严禁再回填到 `01-schema.sql`，统一通过前向增量迁移演进。**

## 环境策略

1. **全新环境 / 线上首次上线（空库）**
   - Docker 首次启动会自动执行 `deploy/postgres/init/01-schema.sql` 与 `02-checkpoint.sql` 建立完整 v2 基线；
   - 随后执行一次 `python3 scripts/db_migrate.py up`，自动记录 `001_v2_schema_cleanup`（安全空操作）并追平后续增量迁移。
2. **开发环境快速重置（不保留测试数据）**
   ```bash
   docker compose -f deploy/docker-compose.yml down -v
   docker compose -f deploy/docker-compose.yml up -d
   python3 scripts/db_migrate.py up
   ```
3. **线上后续每次发版更新（保留全部历史数据）**
   ```bash
   # 1. 发版前备份快照
   docker exec learn-agent-postgres pg_dump -U "$INFRA_USER" -d learn_agent > backup_$(date +%Y%m%d_%H%M%S).sql
   # 2. 预览待执行迁移
   python3 scripts/db_migrate.py status
   python3 scripts/db_migrate.py up --dry-run
   # 3. 事务执行增量迁移（单文件独立事务，失败自动回滚）
   python3 scripts/db_migrate.py up
   ```

## 文件命名与编写红线

- **命名格式**：三位及以上递增编号 + 小写下划线描述，如 `002_add_user_quota.sql`、`003_add_audit_log.sql`。
- **只增不改**：已经合并并在线上执行过的迁移文件**严禁修改**（`db_migrate.py` 会校验 SHA-256 防止漂移）；如需修正请新增下一个编号的文件。
- **幂等优先**：尽量使用 `IF NOT EXISTS` / `IF EXISTS` / `DO $$ ... $$` / `ON CONFLICT DO NOTHING`；若要给已有表新增 `NOT NULL` 列，必须拆成「先加可空列 → 回填历史数据 → 再加 `SET NOT NULL`」三步。
