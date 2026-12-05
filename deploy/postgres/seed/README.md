# 系统数据基线种子目录（`deploy/postgres/seed/`）

本目录用于管理**含敏感凭证或随环境定制的系统级初始数据**（发信邮箱池 `system.mail_accounts` + 初始管理员账号 `identity.users` / `identity.user_roles`），配合 `scripts/db_seed.py` 使用。

> **安全红线**：`*.local.json` 已加入 `.gitignore`，严禁将包含真实 SMTP 授权码或管理员密码的文件提交到 Git 仓库。

## 标准用法

### 1. 从当前本地数据库一键导出系统数据（发信邮箱池 + 管理员）

```powershell
python scripts/db_seed.py export
```

默认生成 `deploy/postgres/seed/system_seed.local.json`（已被 `.gitignore` 忽略）。脚本会用当前环境的 `MODEL_API_KEY_ENCRYPTION_SECRET` 解密发信邮箱授权码并保存，确保导入到其他环境时可用目标环境的密钥重新加密。

### 2. 开发库重建或线上首次初始化时一键导入

```powershell
# 1. 重建空库（自动执行 01-schema.sql 与 02-checkpoint.sql 建表与静态 RBAC 基线）
docker compose -f deploy/docker-compose.yml down -v
docker compose -f deploy/docker-compose.yml up -d

# 2. 执行增量迁移（如有）
python scripts/db_migrate.py up

# 3. 导入私有系统数据（预览可加 --dry-run）
python scripts/db_seed.py apply --dry-run
python scripts/db_seed.py apply
```

- **幂等安全**：重复执行 `apply` 不会产生重复邮箱或重复管理员账号；已有邮箱按 `(smtp_host, username, from_email)` 幂等更新，已有管理员保留原密码并确保绑定 `admin` 角色。
- **跨环境加密**：`apply` 自动使用目标环境 `backend/.env` 中的 `MODEL_API_KEY_ENCRYPTION_SECRET` 重新加密所有 SMTP 授权码，更换线上密钥也不会出现解密失败。
