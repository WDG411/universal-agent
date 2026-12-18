# 07 · 管理员控制台与系统运维模块设计文档

> **文档状态**：生产落地版（2026-12-18）  
> **对照依据**：数据库基线 `deploy/migrations/001_schema.sql`、现役 Rust/React/Android 实现（`crates/gateway-server/src/domains/console/*`、`frontend/src/features/console/*`、`agent-react-android/.../ui/console/*`）

---

## 1. 模块定位与边界

### 1.1 核心职责
管理员控制台与系统运维模块是 `agent-react` 的全站治理控制面，负责：
1. **用户治理**：全站用户检索、资料与邮箱编辑、账号启用/禁用、SEC-02 安全信封密码查看、管理员协助重置密码并强制踢出在线会话、永久删除账号与角色分配。
2. **RBAC 角色与细粒度权限矩阵**：管理系统内置与自定义角色、权限点分组清单、角色-权限多对多绑定，以及全站控制台接口的细粒度权限拦截。
3. **系统受控接口开关**：通过 `system.settings` 动态治理 3 项核心受控入口：`auth_register`（公开用户注册，与 `registration_enabled` 同步）、`knowledge_entry`（知识库总控开关，关闭后全站禁用知识库操作与检索并停止本机 Milvus 服务，开启后恢复入口并启动 Milvus）以及 `voice_sessions`（实时语音通话会话创建）。
4. **系统提示词与合规规则治理**：基于 `system.system_prompts` 维护各模型职责系统提示词的版本化热更新与恢复默认。
5. **系统公告生命周期管理**：草稿创建、内容编辑、级别设置（`info` / `warning` / `important`）、上下线切换、删除与面向全站用户的生效公告推送。
6. **发信邮箱池治理（SMTP Pool）**：基于 `system.mail_accounts` 维护多组加密 SMTP 账号，支持优先级主备调度、故障自动切换、SSRF 防护校验、连通性测试及发送成败计数。
7. **本地 GPU TTS 引擎热切与显存治理**：提供 `/api/console/tts/{engines,switch,power}` 控制台接口，支持在 `qwen3_tts`、`cosyvoice3`、`cosyvoice2` 之间热切换及手动启停 `cosyvoice-tts.service` 释放 RTX 3060 显存。
8. **系统数据大屏与每日指标**：汇总实时在线、当日 DAU、API/对话/邮件高频计数与 `system.daily_metrics` 7/14/30 天日维度趋势与分布。
9. **前端运维诊断工作台**：提供可调宽右侧诊断抽屉（SSE 事件时间线回放、知识库召回来源溯源标签页），辅助排查流式对话与检索链路。

### 1.2 不做什么（边界声明）
- **不负责用户自身登录与令牌签发**：登录、注册、JWT 验签与刷新由 `auth` 模块负责；控制台仅调用 `SessionStore` 执行强制下线或读取 `AuthPrincipal`。
- **不承担个人模型目录业务推理**：用户自有模型平台/API Key 与模型配置属于 `model_catalog` 域，控制台仅提供治理入口或只读统计聚合，不介入对话路由推理。
- **不直接操作 Milvus/MinIO 业务数据清理**：删除用户等级联清理动作仅在 PostgreSQL 事务内写入 `infra.outbox_events`，由 `09-infra-and-reliability` 的 `OutboxRelay` 与 `q.resource.cleanup` 异步执行。
- **严禁明文传输或落盘敏感凭据**：用户密码（SEC-01）与 SMTP 密码均须 AES-256-GCM 密文落库；接口返回一律走 SEC-02 Fail-Closed `X-Client-Pubkey` 混合信封加密。

### 1.3 对外提供的 Rust Trait / Service 接口与跨模块依赖

> 以下签名为领域概念接口契约，现役落点以 `crates/gateway-server/src/domains/console/` 实际实现为准。

| 组件 | 定位 | 核心方法 / 职责 |
| :--- | :--- | :--- |
| `ConsoleStore`（trait） & `PgConsoleStore` | 控制台仓储抽象与 PostgreSQL 生产实现（`domains/console/pg/`） | 凭据 CRUD、角色/权限点/绑定 CRUD、系统设置读写、系统提示词版本化读写、公告 CRUD、发信邮箱池 CRUD、每日指标与大屏统计查询 |
| `ConsoleService`（struct） | 控制台领域服务门面 | 编排用户/角色/接口开关/提示词/公告/邮箱池/大屏用例，实施防自锁校验、SEC-02 信封封装与缓存/配置刷新事件发布 |
| `MailPoolDispatcher`（`infra/smtp.rs`） | 跨模块发信调度器（供 `auth` 注册发码与控制台测试复用） | 按 `enabled=true, priority ASC, last_used_at ASC NULLS FIRST` 轮询发信、失败自动转移、写回 `last_used_at`/`last_error` 与 `mail_sent`/`mail_failed` 指标 |
| `AnalyticsCollector`（`domains/console/http/apis_analytics.rs`） | 运行指标采集与刷盘器 | 供 HTTP 中间件与对话/知识库/邮件服务上报高频指标，并定时 `GREATEST` 幂等刷盘至 `system.daily_metrics` |

**跨模块依赖**：
- 依赖 `auth`（`AuthPrincipal`、`UserStore`、`SessionStore`、权限校验）；
- 依赖 `crypto`（`CipherEngine`、SEC-01 可逆加解密、SEC-02 `parse_client_pubkey_header` / `wrap_optional_secret`）；
- 依赖 `streams`（`EventStreamHub::publish_config_refresh` 广播角色/公告/提示词配置变更）；
- 依赖 `infra`（PG 事务连接、Redis Cache-Aside 缓存与 `Idempotency-Key` 防重、Outbox 入队、出站 SSRF 校验）。

---

## 2. 生产实现基线（已全量落地）

以下能力均已在 `crates/gateway-server/src/domains/console/` 中完整落库并接入 Web 与 Android 管理端：

| 子域 / 能力 | 生产实现位置 | 关键治理与安全规则 |
| :--- | :--- | :--- |
| **用户列表、编辑、状态、强退、删号与 SEC-02 密码查看** | `domains/console/http/users_roles.rs` + `pg/` | 返回 `active_sessions`、`roles`、`last_login_at`；密码查看强制 `X-Client-Pubkey` Fail-Closed；内置防自我禁用/防自我删号/防自我降权/防清空最后管理员 4 条硬规则；删号写 Outbox 级联清理 |
| **角色与细粒度权限矩阵** | `domains/console/http/{users_roles,roles,rbac}.rs` + `pg/` | 完整落库 `identity.{roles,permissions,role_permissions,user_roles}`，支持权限点清单、自定义角色 CRUD、内置角色防删与 `admin` 核心权限保护 |
| **受控接口开关（3 项总控）** | `domains/console/http/apis_analytics.rs` + `milvus_control.rs` | 维护 `auth_register`（`POST /api/auth/register`）、`knowledge_entry`（`ALL /api/knowledge/*`，关闭时联动停止本机 Milvus 服务）与 `voice_sessions`（`POST /api/voice/sessions`） |
| **系统提示词版本化管理** | `domains/console/http/prompts.rs` + `pg/` | 统一托管全部系统提示词（含 `router`、`chitchat`、`normal`、`voice`、`auto_title`、`reviewer`、`reviewer_rules`、`memory_extractor`、`query_expansion`、`document_repair`、`pstn_*`），零业务硬编码；支持列表查询、更新与恢复默认，留空即关闭对应能力 |
| **系统公告管理** | `server/ext/announcements_settings.rs` + `pg/` | 严格拆分公开生效公告 `GET /api/announcements`（`published=true`）与控制台全量 CRUD 接口 |
| **发信邮箱池（SMTP Pool）** | `domains/console/http/mail.rs` + `infra/smtp.rs` | 支持多账号 CRUD、`POST/GET` 统一 SEC-02 密文回传（无 `X-Client-Pubkey` 严格返回 `null` 不泄露明文）、优先级轮询故障转移、出站 SSRF 校验与连通性测试 |
| **本地 TTS 引擎管理** | `domains/console/http/tts_engines.rs` | 支持 `GET /api/console/tts/engines`、`POST /api/console/tts/switch` 与 `POST /api/console/tts/power`，联动更新配置与 `cosyvoice-tts.service` 状态 |
| **数据大屏与每日指标** | `domains/console/http/apis_analytics.rs` + `pg/` | 聚合实时活跃、DAU 与 `system.daily_metrics` 7/14/30 天多维趋势 |
| **运维诊断抽屉** | `frontend/src/features/diagnostics/` & Android `ChatInspectorDrawer` | 实时展示对话 SSE 帧时间线与知识库引用溯源详情 |

## 3. 数据模型与存储映射

### 3.1 PostgreSQL 核心表（`deploy/migrations/001_schema.sql`）

全库严格采用**逻辑外键**（无物理 `FOREIGN KEY`），关联一致性与级联清理由应用层事务 + Outbox 维护。

1. **`identity.users`**（用户主表）
   - 关键列：`id bigint`（自增主键）、`username varchar(80) UNIQUE`、`email varchar(255) UNIQUE`（小写约束）、`password_hash text`（SEC-01 格式 `pwd:<key_version>:<base64>`）、`password_key_version varchar(32) DEFAULT 'v1'`、`status varchar(30) CHECK ('active' | 'disabled')`、`last_login_at timestamptz`、`created_at`、`updated_at`（触发器 `trg_users_touch_updated_at` 自动维护）。
2. **`identity.roles` / `identity.permissions` / `identity.role_permissions` / `identity.user_roles`**（RBAC 四表）
   - `identity.roles`：`code varchar(40) PK`、`name varchar(80)`、`description varchar(255)`、`is_system boolean DEFAULT true`、`created_at`。内置种子：`admin`、`user`。
   - `identity.permissions`：`code varchar(80) PK`、`description varchar(255)`、`created_at`。
   - `identity.role_permissions`：联合主键 `(role_code, permission_code)`。
   - `identity.user_roles`：联合主键 `(user_id, role_code)`，索引 `ix_user_roles_role (role_code)`。
   - **全量权限种子（已齐备于 `001_schema.sql`）**：`identity.permissions` 与 `identity.role_permissions('admin', ...)` 已包含 `console:apis:read`、`console:apis:write`、`console:mail:read`、`console:mail:write` 等全部 15 项权限点，与 `domains/console/http/mod.rs` 一致。
3. **`identity.sessions`**（可撤销会话表）
   - 关键列：`id uuid PK`、`user_id bigint`、`ip_address inet`、`user_agent text`、`last_seen_at`、`expires_at`、`revoked_at`。
   - 控制台统计活跃会话依赖部分索引 `ix_sessions_owner_active_expires (user_id, expires_at DESC) WHERE revoked_at IS NULL`。
4. **`system.settings`**（全局 KV 配置表）
   - 关键列：`key varchar(80) PK`、`value jsonb`、`updated_at`、`updated_by bigint`。
   - 种子：`('registration_enabled', 'true'::jsonb)`。
5. **`system.system_prompts`**（系统提示词独立表）
   - 关键列：`key varchar(80) PK`、`name varchar(120)`、`content text`、`version integer DEFAULT 1 CHECK (version >= 1)`、`updated_by bigint`、`created_at`、`updated_at`。
6. **`system.announcements`**（系统公告表）
   - 关键列：`id uuid PK`、`title varchar(120)`、`content text`、`level varchar(16) CHECK ('info' | 'warning' | 'important')`、`published boolean DEFAULT false`、`created_by bigint`、`created_at`、`updated_at`。
   - 索引：`ix_announcements_published_updated (published, updated_at DESC)`。
7. **`system.mail_accounts`**（SMTP 发信邮箱池表）
   - 关键列：`id uuid PK`、`name varchar(80)`、`smtp_host varchar(255)`、`smtp_port integer CHECK (1..65535)`、`use_tls boolean DEFAULT true`、`username varchar(255)`、`password_ciphertext bytea`（AES-256-GCM 密文）、`from_email varchar(255)`（小写约束）、`from_name varchar(120)`、`enabled boolean DEFAULT true`、`priority integer DEFAULT 100 CHECK (0..10000)`、`last_used_at timestamptz`、`last_error varchar(500)`、`created_at`、`updated_at`。
   - 调度索引：`ix_mail_accounts_dispatch (enabled, priority ASC, last_used_at ASC NULLS FIRST)`。
8. **`system.daily_metrics`**（每日运行指标汇总表）
   - 关键列：`metric_date date PK`、`active_users`、`new_users`、`chat_runs`、`chat_runs_completed`、`chat_runs_failed`、`documents_uploaded`、`mail_sent`、`mail_failed`（均为非负 `integer`）、`api_requests bigint`、`updated_at`。

### 3.2 Redis 与事件流资源命名

| 资源类型 | Key / Stream 名称（前缀 `{prefix}` 默认 `agent`） | TTL / 保留策略 | 用途说明 |
| :--- | :--- | :--- | :--- |
| RBAC 缓存 | `{prefix}:rbac:user_roles:{user_id}`、`{prefix}:rbac:role_perms:{role_code}` | 86400s（写后精准删除） | 避免每次请求查 PG 权限矩阵 |
| 控制台列表缓存 | `{prefix}:console:roles`、`{prefix}:console:permissions`、`{prefix}:console:apis`、`{prefix}:console:announcements:all`、`{prefix}:console:mail_accounts` | 86400s（写后精准删除） | 其中 `mail_accounts` 缓存**仅存 Base64 密文字节**，严禁存明文 SMTP 密码 |
| 公开公告与设置缓存 | `{prefix}:sys:announcements:active`、`{prefix}:sys:setting:{key}` | 86400s（写后精准删除） | 高频读取的生效公告与注册开关 |
| 实时指标结构 | `{prefix}:analytics:online`（ZSET）、`{prefix}:analytics:dau:{YYYY-MM-DD}`（HyperLogLog）、`{prefix}:analytics:daily:{YYYY-MM-DD}`（Hash） | online: 600s；dau/daily: 8 天 | 5m 在线、当日去重 DAU、8 项日维度原子计数 |
| 大屏短时缓存 | `{prefix}:analytics:overview:{days}` | 30s（`force_refresh=true` 绕过） | 保护 PG 聚合查询不被频繁刷新击穿 |
| 幂等键 | `{prefix}:idempotency:{scope}:{actor_id}:{sha256(key)}` | pending: 60s；done: 300s | 保护新建角色、公告、邮箱防重提交 |
| 配置变更广播流 | `stream:system:config`（`EventKind::ConfigRefresh`） | `XTRIM MAXLEN ~ 1000` | 广播角色/公告/提示词变更，唤醒多实例或前端刷新 |

---

## 4. Web & Android 统一接口契约

> **端侧边界**：管理控制台路由（`/api/console/*`）向具备对应细粒度权限的 **Web 管理员与 Android 管理控制台（8 标签页 `ConsoleScreen` / `AdminConsoleRepository`）** 开放；普通登录用户（Web & Android）仅消费公开生效公告接口 `GET /api/announcements/active` 与配置刷新流 `GET /api/streams/config`。为平滑过渡，当前 `/api/admin/*` 路由可作为过渡别名，最终统一收口至 `/api/console/*`。

### 4.1 路由总览与 RBAC 权限矩阵

| 方法与路径 | 所需权限 | 请求头 / 特殊契约 | 核心请求体 / 查询参数 | 响应概要与主要错误码 |
| :--- | :--- | :--- | :--- | :--- |
| `GET /api/console/status` | `console:access` | Bearer JWT | — | `200 {"ok":true}`；`403 FORBIDDEN` |
| `GET /api/console/analytics/overview` | `console:analytics:read` | Bearer JWT | `?days=7\|14\|30&force_refresh=bool` | `200 AnalyticsOverviewResponse`（含 `realtime`、`totals`、状态分布、`top_active_users`、`daily_series`） |
| `GET /api/console/users` | `console:users:read` | 可选 `X-Client-Pubkey`（SEC-02） | — | `200 ConsoleUserItem[]`（含 `password_encrypted`、`active_sessions`、`roles`、`last_login_at`）；`400 INVALID_CLIENT_PUBKEY` |
| `GET /api/console/users/{user_id}/password` | `console:users:read` | 必填 `X-Client-Pubkey`（SEC-02） | — | `200 {"user_id","password_envelope","key_version"}`；缺公钥返回 `password_envelope: null`；`404 USER_NOT_FOUND` |
| `POST /api/console/users/update` | `console:users:write`（改角色额外校验 `console:users:assign_roles`） | 可选 `X-Client-Pubkey` | `{user_id, username, email, role_code, status, password?}` | `200 ConsoleUserItem`；`409 USERNAME_TAKEN / EMAIL_TAKEN / CANNOT_DISABLE_SELF / CANNOT_REVOKE_OWN_ADMIN / LAST_ADMIN_REQUIRED` |
| `POST /api/console/users/set-status` | `console:users:write` | 可选 `X-Client-Pubkey` | `{user_id, status: "active"\|"disabled"}` | `200 ConsoleUserItem`（禁用同步吊销全部会话）；`409 CANNOT_DISABLE_SELF` |
| `POST /api/console/users/{user_id}/reset-password` | `console:users:write` | Bearer JWT | `{new_password}`（长度 ≥ 6） | `200 {"reset":true,"revoked_sessions":N}` |
| `POST /api/console/users/revoke-sessions` | `console:users:write` | Bearer JWT | `{user_id}` | `200 {"ok":true,"revoked_sessions":N}` |
| `POST /api/console/users/delete` | `console:users:write` | Bearer JWT | `{user_id}` | `200 {"ok":true}`（同步写 Outbox 异步清理关联 MinIO/Milvus 资源）；`409 CANNOT_DELETE_SELF / LAST_ADMIN_REQUIRED` |
| `POST /api/console/users/set-roles` | `console:users:assign_roles` | 可选 `X-Client-Pubkey` | `{user_id, role_codes: string[]}` | `200 ConsoleUserItem`；`404 ROLE_NOT_FOUND`；`409 CANNOT_REVOKE_OWN_ADMIN / LAST_ADMIN_REQUIRED` |
| `GET /api/console/tts/engines` | `console:access` | Bearer JWT | — | `200` 返回本地 GPU TTS 网关可用引擎（`qwen3_tts`/`cosyvoice3`/`cosyvoice2`）、当前激活引擎与运行时健康状态 |
| `POST /api/console/tts/switch` | `system:settings:write` | Bearer JWT | `{engine}` | `200` 切换默认本地 TTS 引擎并按需重启 `cosyvoice-tts.service` |
| `POST /api/console/tts/power` | `system:settings:write` | Bearer JWT | `{action: "start"\|"stop"\|"restart"}` | `200` 控制 `cosyvoice-tts.service` 启停（停止后释放 GPU 显存） |
| `GET /api/console/permissions` | `console:roles:read` | Bearer JWT | — | `200 PermissionItem[]`（`{code, group, description}`） |
| `GET /api/console/roles` | `console:roles:read` | Bearer JWT | — | `200 RoleItem[]`（`{code, name, description, is_system, permissions, user_count, created_at}`） |
| `POST /api/console/roles/create` | `console:roles:write` | 可选 `Idempotency-Key` | `{code, name, description, permissions}` | `201 RoleItem`；`409 ROLE_ALREADY_EXISTS`；`404 PERMISSION_NOT_FOUND` |
| `POST /api/console/roles/update` | `console:roles:write` | Bearer JWT | `{code, name, description, permissions}` | `200 RoleItem`；`409 ADMIN_CORE_PERMISSION_REQUIRED` |
| `POST /api/console/roles/delete` | `console:roles:write` | Bearer JWT | `{code}` | `200 {"ok":true}`；`409 CANNOT_DELETE_SYSTEM_ROLE` |
| `GET /api/console/apis` | `console:apis:read` | Bearer JWT | — | `200 ManagedApiItem[]` |
| `POST /api/console/apis/toggle` | `console:apis:write` | Bearer JWT | `{key, enabled}` | `200 ManagedApiItem`；`404 MANAGED_API_NOT_FOUND` |
| `GET /api/console/prompts` | `console:prompts:write` / `system:settings:write` | Bearer JWT | — | `200 SystemPromptItem[]`（含 `key, name, role, content, default_content, version, is_customized, updated_at`） |
| `POST /api/console/prompts/update` | `console:prompts:write` / `system:settings:write` | Bearer JWT | `{key, content}` | `200 SystemPromptItem`（`version + 1`）；`422 SYSTEM_PROMPT_EMPTY`；`404 SYSTEM_PROMPT_NOT_FOUND` |
| `POST /api/console/prompts/reset` | `console:prompts:write` / `system:settings:write` | Bearer JWT | `{key}` | `200 SystemPromptItem`（恢复内置默认） |
| `GET /api/console/announcements` | `console:announcements:read` | Bearer JWT | — | `200 AnnouncementItem[]`（含草稿） |
| `POST /api/console/announcements/create` | `console:announcements:write` | 可选 `Idempotency-Key` | `{title, content, level, published}` | `201 AnnouncementItem` |
| `POST /api/console/announcements/update` | `console:announcements:write` | Bearer JWT | `{id, title, content, level, published}` | `200 AnnouncementItem`；`404 ANNOUNCEMENT_NOT_FOUND` |
| `POST /api/console/announcements/toggle` | `console:announcements:write` | Bearer JWT | `{id, published}` | `200 AnnouncementItem` |
| `POST /api/console/announcements/delete` | `console:announcements:write` | Bearer JWT | `{id}` | `200 {"ok":true}` |
| `GET /api/announcements/active` | 登录用户（Web & Android） | Bearer JWT | — | `200 AnnouncementItem[]`（**仅返回 `published=true`**，按 `updated_at DESC`） |
| `GET /api/console/mail-accounts` | `console:mail:read` | 可选 `X-Client-Pubkey`（SEC-02） | — | `200 MailAccountItem[]`（含 `password_encrypted`、`last_used_at`、`last_error`） |
| `POST /api/console/mail-accounts/create` | `console:mail:write` | 可选 `Idempotency-Key` + `X-Client-Pubkey` | `{name, smtp_host, smtp_port, use_tls, username, password, from_email, from_name, enabled, priority}` | `201 MailAccountItem`；`422 INVALID_SMTP_HOST / INVALID_EMAIL` |
| `POST /api/console/mail-accounts/update` | `console:mail:write` | 可选 `X-Client-Pubkey` | `{id, ... , password?}` | `200 MailAccountItem`；`404 MAIL_ACCOUNT_NOT_FOUND` |
| `POST /api/console/mail-accounts/toggle` | `console:mail:write` | 可选 `X-Client-Pubkey` | `{id, enabled}` | `200 MailAccountItem` |
| `POST /api/console/mail-accounts/delete` | `console:mail:write` | Bearer JWT | `{id}` | `200 {"ok":true}` |
| `POST /api/console/mail-accounts/test` | `console:mail:write` | 可选 `X-Client-Pubkey` | `{id, to_email}` | `200 MailAccountItem`（更新 `last_used_at` 并清空 `last_error`）；`502 MAIL_TEST_FAILED`（写入 `last_error`） |
| `GET /api/console/credentials` / `POST /api/console/credentials` | 登录用户本人 | GET 需 `X-Client-Pubkey`（SEC-02） | POST: `{provider, label, secret}` | 个人加密凭据存取，缺公钥 Fail-Closed 返回 `secret_encrypted: null` |

---

## 5. 关键流程、状态机与边界红线

### 5.1 现役代码文件落点

- **Rust 后端（`crates/gateway-server/src/domains/console/`）**：
  - `http/{mod,users_roles,mail_prompts,apis_analytics,milvus_control,tts_engines}.rs`：控制台全部 HTTP 路由处理器（用户/RBAC、公告/邮箱池/提示词、受控接口与指标大屏、Milvus 启停联动、本地 TTS 引擎控制）。
  - `service.rs`：控制台领域服务门面与防自锁业务规则校验。
  - `pg/{mod,types,tests}.rs`：PostgreSQL 持久化实现（覆盖 `identity.*` 与 `system.*` 全表）。
- **Web & Android 前端**：
  - Web `frontend/src/features/console/`（含大屏、用户、角色、受控接口、提示词、公告、邮箱池、TTS 引擎管理）与 `features/diagnostics/`。
  - Android `ui/console/`（8 个管理 Tab：`AnalyticsTab`、`UsersTab`、`RolesTab`、`ApisTab`、`PromptsTab`、`AnnouncementsTab`、`MailTab`、`TtsTab`）。

### 5.2 关键安全与业务红线
1. **SEC-02 Fail-Closed 铁律**：所有返回密码/SMTP 凭据/个人密钥的 GET 或变更回显接口，必须先调用 `parse_client_pubkey_header`；无公钥一律返回 `null`，非法或弱公钥一律返回 `400 INVALID_CLIENT_PUBKEY`，绝不回退明文。
2. **RBAC 防锁死铁律**：
   - 禁止禁用当前操作者自身（`CANNOT_DISABLE_SELF`）；
   - 禁止删除当前操作者自身（`CANNOT_DELETE_SELF`）；
   - 禁止移除当前操作者自身的 `admin` 角色（`CANNOT_REVOKE_OWN_ADMIN`）；
   - 禁止将全站最后一名 `admin` 降权或删除（`LAST_ADMIN_REQUIRED`）；
   - 禁止删除 `is_system=true` 的内置角色（`CANNOT_DELETE_SYSTEM_ROLE`）；
   - 禁止从 `admin` 角色移除核心 5 项权限：`console:access`、`console:users:read`、`console:users:assign_roles`、`console:roles:read`、`console:roles:write`（`ADMIN_CORE_PERMISSION_REQUIRED`）。
3. **发信邮箱池故障转移与 SSRF 防护**：
   - 创建、更新与发送前均须执行 DNS + IP 出站安全校验，拦截环回地址（`127.0.0.0/8`, `::1`）、私网段（`10/8`, `172.16/12`, `192.168/16`）及云元数据地址（`169.254.169.254`）；
   - 发信按 `(priority ASC, last_used_at ASC NULLS FIRST, created_at ASC)` 顺序尝试，单账号失败记录 `last_error`（截断 500 字符）与 `mail_failed + 1` 并立即切换下一个可用账号；成功则更新 `last_used_at`、清空 `last_error` 并记录 `mail_sent + 1`；
   - 邮箱池列表写入 Redis 缓存时**仅存 `password_ciphertext_b64`**，严禁明文进入 Redis。
4. **缓存一致性与指标刷盘幂等**：
   - 控制台写操作提交 PG 事务后立即删除对应 Redis 缓存键（Cache-Aside），Redis 异常时静默降级回源 PG；
   - `system.daily_metrics` 刷盘采用 `INSERT ... ON CONFLICT (metric_date) DO UPDATE SET col = GREATEST(EXCLUDED.col, system.daily_metrics.col)`，杜绝多副本或重放覆盖更大计数值。

---

## 6. 验收标准与测试矩阵

| 层级 | 测试用例 / 场景 | 预期结果 |
| :--- | :--- | :--- |
| **单元测试（Rust）** | SEC-02 缺公钥 / 非法公钥 / 合法 RSA-2048 公钥查看用户密码与邮箱密码 | 缺公钥返回 `None`；非法公钥 `400 INVALID_CLIENT_PUBKEY`；合法公钥返回 `enc:v1:...` 且客户端可解出原文 |
| **单元测试（Rust）** | 防自锁保护矩阵（自禁用、自删号、自降权、删最后管理员、清空 `admin` 核心权限、删内置角色） | 全部被精准拦截并返回对应 `409` 业务错误码 |
| **单元测试（Rust）** | 邮箱池主备切换与 SSRF 校验（主账号超时切备账号；`127.0.0.1` / `169.254.169.254` 被拒） | 备账号发送成功并累加 `mail_sent`、主账号写回 `last_error` 与 `mail_failed`；内网 SMTP 返回 `422 INVALID_SMTP_HOST` |
| **集成测试（PG + Redis）** | `PgConsoleStore` 落库 `roles` / `system_prompts` / `announcements` / `mail_accounts` / `daily_metrics` 并校验缓存失效与重启持久化 | 写入后对应 Redis key 被清除；服务重启后数据完整保留；`daily_metrics` 重复刷盘保持 `GREATEST` 单调不减 |
| **集成测试（HTTP + RBAC）** | 仅持有 `console:announcements:read` 的自定义角色访问用户管理与写公告接口 | `GET /api/console/announcements` 返回 `200`；访问 `/api/console/users` 与 `POST /api/console/announcements/create` 均返回 `403` |
| **集成测试（HTTP）** | 关闭 `registration_enabled` 后调用 `/api/auth/send-code` 与 `/api/auth/register` | 均被拦截返回 `403 REGISTRATION_DISABLED`；已注册用户登录不受影响 |
| **端到端验收（Web & Android）** | 1. 管理员在 Web 控制台完成用户密码 SEC-02 查看、重置并确认旧会话立即失效；<br>2. 发布公告后 Web `AnnouncementBanner` 与 Android `/api/announcements/active` 仅显示已发布公告；<br>3. 打开右侧 `InspectorDrawer` 实时观察对话 SSE 帧与知识库引用溯源 | 全链路状态一致，控制台零明文凭据出现在网络抓包或 Redis 缓存中 |
