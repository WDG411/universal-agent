# 系统数据基线种子目录（`deploy/postgres/seed/`）

本目录用于存放**含敏感凭证或随环境定制的系统级初始数据模板**（发信邮箱池 `system.mail_accounts` + 初始管理员账号 `identity.users` / `identity.user_roles`），参考模板见 `system_seed.example.json`。

> **安全红线**：`*.local.json` 已加入 `.gitignore`，严禁将包含真实 SMTP 授权码或管理员密码的文件提交到 Git 仓库。

## 初始化说明

1. **建表与静态 RBAC 基线**：通过 `deploy/docker-compose.yml` 首次启动 PostgreSQL 时，会自动执行 `deploy/migrations/001_schema.sql` 完成 7-Schema 建表与静态角色权限初始化；如需手工增量变更，直接使用 `psql` 执行 SQL 迁移。
2. **管理员与 SMTP 邮箱池基线**：线上由 `gateway-server` 启动时通过受保护运行环境变量（`BOOTSTRAP_ADMIN_*`、`SMTP_*`）及应用主密钥 `APP_SECRET_KEY` 自动完成幂等初始化与加密存储，无需额外 Python 种子脚本。
