# 01 认证与身份模块（Auth & Identity）设计文档

> **文档版本**：2026-12-18（已全量落地 PostgreSQL + Redis + RBAC 生产实现）  
> **基线对照**：历史基线 `f5a4fd9` × 数据库基线 `deploy/migrations/001_schema.sql` × 当前实现 `crates/gateway-server/src/{domains/auth/*,core/config.rs,core/crypto/*,server/router.rs,lib.rs}` & `frontend/src/features/auth/`

---

## 1. 模块定位与边界

### 1.1 核心职责
认证与身份模块负责全站用户账户生命周期、可撤销双令牌会话（Access JWT + Refresh Token）、细粒度 RBAC 权限裁决、注册邮箱验证码与防刷限流，以及 SEC-01 可逆认证加密密码存储。

- **账户注册与登录**：支持用户名/邮箱登录、注册开关校验（`system.settings.registration_enabled`）、注册前实时查重、6 位邮箱验证码校验与原子冷却锁、恒定时间口令校验与防账号枚举（dummy timing guard）。
- **可撤销会话与令牌轮换**：基于 `identity.sessions` + `identity.refresh_tokens` 与 Redis `SessionStore` 实现设备级会话追踪（`session_id` 注入 `OsRng` 64-bit 随机熵防重启碰撞）、Refresh Token 单次消费轮换、重放检测（`REFRESH_REUSED` 同步吊销 PG 与 Redis 整家族会话）、主动登出与管理员强制下线。
- **细粒度 RBAC 授权**：维护 `identity.{roles,permissions,role_permissions,user_roles}` 权限模型，对外提供统一鉴权上下文 `AuthPrincipal`（含 `user_id`、`session_id`、`roles`、`permissions`）及声明式权限守卫 `require_permission(code)`。
- **SEC-01 密码安全存储**：使用主密钥派生的可逆认证加密保存密码，记录 `password_key_version` 支持密钥轮换与管理员 SEC-02 加密查看/协助重置。
- **长连接实时撤销感知**：向 SSE / WebSocket / 流式对话链路广播会话撤销事件，确保会话被撤销或账号被禁用后在有界时间内切断受保护流。

### 1.2 明确边界（不做什么）
- **不负责管理员控制台 UI 列表与用户/角色管理 CRUD 路由**：`/api/admin/users/*`、`/api/admin/roles/*` 归属控制台模块，本模块仅提供底层 `UserStore` / `SessionStore` / `RbacStore` / `CipherEngine` 能力与 `require_permission` 守卫。
- **不负责模型平台 API Key 或第三方业务凭据管理**：模型 API Key 归属 `02-models` 模块；本模块仅提供通用的 SEC-01/SEC-02 密码学原语（`crypto.rs`）。
- **不负责业务数据级联清理**：删除用户或清理会话关联业务资产由 Outbox / RabbitMQ 消费端编排，本模块仅负责 `identity.*` 表内逻辑外键显式清理。
- **不签发绕过鉴权的访客/演示假账号**：生产与测试路径均不内置免密或默认弱口令后门（`BOOTSTRAP_ADMIN_*` 仅在显式配置环境变量时幂等初始化）。

### 1.3 对外提供的 Rust Trait / Service 接口与跨模块依赖

> 以下签名为领域概念接口契约，现役落点以 `crates/gateway-server/src/domains/auth/` 实际实现为准。

#### 对外暴露的核心 Trait 与 Service（位于 `crates/gateway-server/src/domains/auth/`）
```rust
/// 1. 账户存储抽象（PG 实现：PgUserStore；单测实现：InMemoryUserStore）
pub trait UserStore: Send + Sync {
    fn insert_user(&self, user: UserRecord) -> Result<UserRecord, AuthError>;
    fn find_by_id(&self, user_id: &str) -> Option<UserRecord>;
    fn find_by_identifier(&self, username_or_email: &str) -> Option<UserRecord>;
    fn find_by_username(&self, username: &str) -> Option<UserRecord>;
    fn find_by_email(&self, email: &str) -> Option<UserRecord>;
    fn list_users(&self) -> Vec<UserRecord>;
    fn update_password(&self, user_id: &str, new_hash: String, key_version: u16, updated_at: u64) -> Result<UserRecord, AuthError>;
    fn update_profile(&self, user_id: &str, username: Option<&str>, email: Option<&str>) -> Result<UserRecord, AuthError>;
    fn update_status(&self, user_id: &str, status: UserStatus) -> Result<UserRecord, AuthError>;
    fn touch_last_login(&self, user_id: &str, at: u64) -> Result<(), AuthError>;
    fn ping(&self) -> Result<(), String>;
}

/// 2. 细粒度 RBAC 存储抽象（对应 identity.roles / permissions / role_permissions / user_roles）
pub trait RbacStore: Send + Sync {
    fn load_user_roles(&self, user_id: &str) -> Result<Vec<String>, AuthError>;
    fn load_roles_permissions(&self, role_codes: &[String]) -> Result<Vec<String>, AuthError>;
    fn assign_default_role(&self, user_id: &str, role_code: &str) -> Result<(), AuthError>;
}

/// 3. 可撤销会话与刷新令牌存储抽象（PG 实现：PgSessionStore + Redis 状态缓存）
pub trait SessionStore: Send + Sync {
    fn create_session(&self, session: SessionRecord, refresh_token_hash: &[u8]) -> Result<(), AuthError>;
    fn get_session(&self, session_id: &str) -> Option<SessionRecord>;
    fn rotate_refresh_token(&self, old_token_hash: &[u8], new_token_hash: &[u8], ip: Option<&str>, ua: Option<&str>, now: u64) -> Result<SessionRecord, AuthError>;
    fn revoke_session(&self, session_id: &str, revoked_at: u64) -> bool;
    fn revoke_all_for_user(&self, user_id: &str, revoked_at: u64) -> usize;
    fn cleanup_expired(&self, revoked_retention_secs: u64, batch_size: usize) -> Result<(usize, usize), AuthError>;
}

/// 4. 验证码与邮件发信池抽象
pub trait EmailCodeStore: Send + Sync {
    fn acquire_cooldown(&self, purpose: &str, email_digest: &str, ttl_secs: u64) -> Result<(), AuthError>;
    fn release_cooldown(&self, purpose: &str, email_digest: &str);
    fn store_code(&self, purpose: &str, email_digest: &str, code: &str, ttl_secs: u64, cooldown_secs: u64) -> Result<(), AuthError>;
    fn verify_and_consume(&self, purpose: &str, email_digest: &str, code: &str, max_attempts: u32) -> Result<(), AuthError>;
}

pub trait MailDispatcher: Send + Sync {
    fn send_from_pool(&self, to_email: &str, subject: &str, body_text: &str) -> Result<(), AuthError>;
}

/// 5. 鉴权主服务（供 HTTP 路由层、SSE 守卫层、Console 模块调用）
pub struct AuthService { /* ... */ }
// 关键公开方法：
// - check_availability(username, email) -> AvailabilityResult
// - is_registration_enabled() -> bool
// - send_register_email_code(email) -> Result<u64, AuthError>
// - register(username, email, password, email_code) -> Result<UserRecord, AuthError>
// - login(identifier, password, ip, ua) -> Result<IssuedSession, AuthError>
// - refresh(raw_refresh_token, ip, ua) -> Result<IssuedSession, AuthError>
// - verify_token(bearer_token) -> Result<AuthPrincipal, AuthError>
// - logout(session_id_or_refresh_token) -> Result<(), AuthError>
// - require_permission(principal, permission_code) -> Result<(), AuthError>
```

#### 跨模块依赖方向
- **本模块依赖**：`crypto`（`CipherEngine`、HS256 JWT、SHA-256、常量时间比对）、`pg`（PostgreSQL Wire v3 客户端）、`redis`（缓存与滑动窗口限流）、`system.settings`（只读 `registration_enabled`）、`system.mail_accounts`（发信邮箱池）。
- **依赖本模块的下游**：所有受保护 HTTP 路由（`conversations`、`models`、`knowledge`、`voice`、`console`、`streams`）均通过 `GatewayApp::authenticate()` 获取 `AuthPrincipal`；`console` 模块复用 `UserStore`、`SessionStore`、`CipherEngine` 实现用户管理与强制下线。

---

## 2. 生产实现基线（已全量落地）

以下能力均已在 `crates/gateway-server/src/domains/auth/` 与 `infra/redis_pool/` 中完整实现并接入生产：

| 能力项 | 生产实现机制 | 关键保障 |
| :--- | :--- | :--- |
| **用户表落库与权限隔离** | `PgUserStore`（`domains/auth/pg.rs`）事务写入 `identity.users` 与 `identity.user_roles`，强制赋予默认角色 `user`，登录成功后原子更新 `last_login_at` | 彻底杜绝注册提权风险，触发器自动初始化 `model_catalog.revision` |
| **SEC-01 密码加密与轮换** | `core/crypto/` + `core/aes_gcm.rs` 统一生成 `pwd:<key_version>:<base64>` 认证密文，兼容旧格式并在登录校验通过后平滑升级至最新 `active_key_version` | 满足管理员控制台 SEC-02 安全查看与协助重置密码需求 |
| **注册邮箱验证码** | 基于 Redis 存储 `email_code` / `email_cooldown` / `email_attempts`，60s 冷却锁、300s TTL、最多 5 次输错自动作废、SMTP 发送失败回滚冷却锁 | 使用操作系统密码学安全随机源生成 6 位数字验证码 |
| **发信邮箱池调度** | `infra/smtp.rs` 按 `(enabled=true, priority ASC, last_used_at ASC NULLS FIRST)` 轮询 `system.mail_accounts`，解密 `password_ciphertext` 并做 SSRF 校验 | 主备故障自动切换，记录 `last_error` 与 `system.daily_metrics` |
| **可撤销会话与 Refresh Token 轮换** | `PgSessionStore` 持久化 `identity.sessions` 与 `identity.refresh_tokens`（存 SHA-256 摘要），叠加 `infra/redis_pool/session_cache.rs` 加速校验；`POST /api/auth/refresh` 执行单次轮换 | 旧 Refresh Token 重放触发整家族会话吊销并返回 `401 REFRESH_REUSED` |
| **细粒度 RBAC 权限矩阵** | `AuthPrincipal` 携带 `roles` 与 `permissions`，支持 `require_permission(code)` 守卫；`GET /api/auth/me` 返回完整角色与权限集合 | 全部管理控制台与敏感接口按细粒度权限点拦截 |
| **注册开关、实时查重与限流** | 实时读取受控开关 `auth_register`（同步 `system.settings.registration_enabled`），支持用户名/邮箱实时查重与 Redis 滑动窗口限流 | 不存在用户登录时执行恒定时间 dummy 校验防时序枚举 |
| **长连接实时撤销监听** | `infra/streams.rs` 与 `server/http_server/sse.rs` 在长连接 SSE 推送循环中关联会话状态守卫 | 账号禁用或管理员踢线后及时切断受保护流 |

## 3. 数据模型与存储映射

### 3.1 PostgreSQL 表结构映射（全库逻辑外键，无物理 `FOREIGN KEY`）

#### 1. `identity.users`（用户主表）
| 字段 | 类型与约束 | 说明 |
|---|---|---|
| `id` | `bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY` | 用户全局唯一自增 ID |
| `username` | `varchar(80) NOT NULL UNIQUE`, `CHECK (length(btrim(username)) > 0)` | 用户名（大小写敏感存储，登录查重按 `lower(username)` 兼容） |
| `email` | `varchar(255) NOT NULL UNIQUE`, `CHECK (length(btrim(email)) > 0)`, `CHECK (email = lower(email))` | 小写归一化邮箱 |
| `password_hash` | `text NOT NULL`, `CHECK (length(btrim(password_hash)) > 0)` | SEC-01 可逆认证密文，目标规范 `pwd:<key_version>:<base64(nonce\|\|ciphertext\|\|tag)>` |
| `password_key_version` | `varchar(32) NOT NULL DEFAULT 'v1'`, 非空检查 | 密钥版本号（如 `v1`、`v2`），带索引 `ix_users_key_version` 支持滚动轮换扫描 |
| `status` | `varchar(30) NOT NULL DEFAULT 'active'`, `CHECK (status IN ('active', 'disabled'))` | 账户状态；`disabled` 禁止登录、刷新及访问受保护接口 |
| `last_login_at` | `timestamptz` | 最近登录时间（触发器 `trg_users_touch_updated_at` 显式忽略此列变更，不污染 `updated_at`） |
| `created_at` / `updated_at` | `timestamptz NOT NULL DEFAULT now()` | 审计时间戳，索引 `ix_users_created_at` |

#### 2. RBAC 四表（`identity.roles` / `permissions` / `role_permissions` / `user_roles`）
- **`identity.roles`**：`code varchar(40) PK`、`name varchar(80) NOT NULL`、`description varchar(255)`、`is_system boolean DEFAULT true`、`created_at timestamptz`。内置种子：`admin`、`user`。
- **`identity.permissions`**：`code varchar(80) PK`、`description varchar(255)`、`created_at timestamptz`。内置 11 个种子权限点（`console:access`、`console:analytics:read`、`console:users:{read,write,assign_roles}`、`console:roles:{read,write}`、`console:prompts:write`、`console:announcements:{read,write}`、`system:settings:write`）。
- **`identity.role_permissions`**：复合主键 `(role_code, permission_code)`（逻辑外键）。
- **`identity.user_roles`**：复合主键 `(user_id, role_code)` + `created_at`，索引 `ix_user_roles_role (role_code)`。

#### 3. `identity.sessions`（可撤销设备会话表）
| 字段 | 类型与约束 | 说明 |
|---|---|---|
| `id` | `uuid PRIMARY KEY DEFAULT gen_random_uuid()` | 会话唯一标识（对应 JWT `sid`） |
| `user_id` | `bigint NOT NULL`（逻辑外键 `identity.users.id`） | 归属用户 |
| `ip_address` | `inet` | 最近一次登录/刷新的客户端 IP |
| `user_agent` | `text` | 客户端 UA（应用层截断 ≤ 512 字符） |
| `last_seen_at` | `timestamptz` | 最近活跃/刷新时间 |
| `created_at` | `timestamptz NOT NULL DEFAULT now()` | 会话创建时间 |
| `expires_at` | `timestamptz NOT NULL`, `CHECK (expires_at > created_at)` | 会话绝对过期时间（不可通过刷新无限续期） |
| `revoked_at` | `timestamptz` | 非空表示已撤销（登出、重放检测、管理员强制下线） |
- **索引**：`ix_sessions_owner (user_id)`、`ix_sessions_expires_at (expires_at)`、`ix_sessions_owner_active_expires (user_id, expires_at DESC) WHERE revoked_at IS NULL`、`ix_sessions_revoked_at (revoked_at) WHERE revoked_at IS NOT NULL`。

#### 4. `identity.refresh_tokens`（刷新令牌轮换表）
| 字段 | 类型与约束 | 说明 |
|---|---|---|
| `token_hash` | `bytea PRIMARY KEY` | 原始高熵随机刷新令牌的 SHA-256（32 字节）摘要，库内永不落明文 |
| `session_id` | `uuid NOT NULL`（逻辑外键 `identity.sessions.id`） | 所属会话家族 ID |
| `issued_at` | `timestamptz NOT NULL DEFAULT now()` | 签发时间 |
| `used_at` | `timestamptz` | 首次被成功轮换的时间；非空后再次提交即判定为重放攻击 |
- **索引**：`ix_refresh_tokens_session (session_id)`、`ix_refresh_tokens_used_at (used_at) WHERE used_at IS NOT NULL`。

#### 5. 跨 Schema 只读/协作依赖表
- **`system.settings`**：读取 `key = 'registration_enabled'`（`jsonb` 布尔值，默认 `true`）。
- **`system.mail_accounts`**：读取启用中的 SMTP 发信池（索引 `ix_mail_accounts_dispatch (enabled, priority ASC, last_used_at ASC NULLS FIRST)`），发信后更新 `last_used_at` / `last_error`。

### 3.2 Redis Key 设计与 TTL

所有 Key 统一带环境命名空间前缀 `{prefix}`（默认 `agent_react`）：

| Redis Key 模式 | 数据结构 | TTL | 用途与一致性策略 |
|---|---|---|---|
| `{prefix}:session:{sid}` | String (`"active"` \| `"revoked"`) | `active`: `30s`（`NX` 写入，不覆盖撤销）；`revoked`: `JWT_TTL_SECS`（覆盖最长 Access Token 寿命） | 会话状态热缓存；`revoked` 命中直接拒签，未命中或 Redis 异常一律回源 PG |
| `{prefix}:rbac:user_roles:{user_id}` | String (JSON `string[]`) | `86400s` (24h) | 用户角色列表缓存；角色变更/注册后写后删除（Cache-Aside） |
| `{prefix}:rbac:role_perms:{role_code}` | String (JSON `string[]`) | `86400s` (24h) | 角色权限点集合缓存；权限矩阵变更后按角色删除 |
| `{prefix}:sys:setting:registration_enabled` | String (JSON `bool`) | `86400s` (24h) | 注册开关缓存；控制台修改后删除 |
| `{prefix}:email_code:{purpose}:{sha256(email)}` | String (6 位数字) | `300s` (5min) | 邮箱验证码存储（`purpose`：`register` / `change_email`）；校验通过或失败 ≥ 5 次立即删除 |
| `{prefix}:email_cooldown:{purpose}:{sha256(email)}` | String (`"1"`) | `60s` | 原子 `SET NX EX` 冷却锁；SMTP 失败时立即 `DEL` 释放 |
| `{prefix}:email_attempts:{purpose}:{sha256(email)}` | String (Integer) | `300s` | 验证码连续输错计数，达到 5 次同时删除 `email_code` 与 `email_attempts` |
| `{prefix}:rl:{scope}:{sha256(key)}` | ZSET (score=ms, member=`{ms}:{rand}`) | `60s` (滑动窗口) | Lua 原子滑动窗口限流（`login-source`、`login-account`、`register-source`、`email-code-source`、`auth-availability-source`、`auth-refresh-source`、`auth-logout-source`） |

---

## 4. Web & Android 统一接口契约

所有接口响应头均应包含 `Cache-Control: no-store`（涉及令牌/凭据的接口强制）。错误响应统一采用网关 JSON 结构：`{"error":{"code":"<CODE>","message":"<中文提示>"}}`（兼容旧字段按契约过渡）。

### 4.1 路由总览

| HTTP 方法与路径 | 认证/权限 | 说明 | 限流阈值（每分钟） |
|---|---|---|---|
| `GET /api/auth/registration-status` | 公开 | 查询全站是否开放新用户注册 | 120 / IP |
| `GET /api/auth/check-availability` | 公开 | 注册前实时校验 `username` 或 `email` 是否可用 | 60 / IP |
| `POST /api/auth/send-code`（兼容别名 `/api/auth/send-email-code`） | 公开 | 发送 6 位注册邮箱验证码 | 10 / IP + 60s/邮箱冷却 |
| `POST /api/auth/register` | 公开 | 校验验证码并注册普通用户（强制 `user` 角色） | 10 / IP |
| `POST /api/auth/login` | 公开（Web 校验 Origin） | 用户名/邮箱 + 密码登录，签发双令牌 | 5×N / IP；N / 账号（默认 N=10） |
| `POST /api/auth/refresh` | Refresh Token（Web Cookie / Android Body） | 轮换 Refresh Token 并签发新 Access Token | 60 / IP |
| `POST /api/auth/logout` | Bearer 或 Refresh Token（Web 校验 Origin） | 撤销当前会话并清除 Cookie | 60 / IP |
| `GET /api/auth/me` | Bearer JWT | 获取当前用户资料与实时 `roles`/`permissions` | 常规 |
| `PATCH /api/auth/profile` | Bearer JWT | 修改当前用户资料（用户名/邮箱） | 10 / 用户 |
| `POST /api/auth/change-password` | Bearer JWT | 校验原密码后修改密码，并撤销其他设备会话 | 5 / 用户 |
| `GET /api/auth/sessions` | Bearer JWT | 列出当前用户活跃设备会话（含 IP、UA、最后活跃时间） | 常规 |
| `POST /api/auth/sessions/{session_id}/revoke` | Bearer JWT | 撤销指定本人设备会话 | 30 / 用户 |

> **Web 与 Android 传输差异约定**：
> - **Web 端**：`POST /api/auth/login` 与 `/refresh` 通过 `Set-Cookie: agent_refresh=<token>; HttpOnly; Secure; SameSite=Strict; Path=/api/auth; Max-Age=<remaining>` 下发刷新令牌，响应体**不回传**明文 `refresh_token`；刷新与登出时必须通过同源/白名单 `Origin` 校验。
> - **Android 端**：请求携带 `X-Client-Platform: android`（无浏览器 Cookie 沙箱），`login`/`refresh` 响应体额外返回 `refresh_token` 与 `refresh_expires_at`（客户端存入 Android Keystore / EncryptedSharedPreferences）；调用 `/refresh` 与 `/logout` 时通过请求体 `{"refresh_token": "..."}` 提交。

### 4.2 核心请求/响应字段契约

1. **`GET /api/auth/registration-status`**
   - 响应 `200`：`{"registration_enabled": true}`
2. **`GET /api/auth/check-availability?username=alice&email=alice@example.com`**
   - 响应 `200`：`{"username_available": true, "email_available": false}`（仅返回传入的字段，未传为 `null`）
3. **`POST /api/auth/send-code`**（兼容 `/api/auth/send-email-code`）
   - 请求：`{"email": "alice@example.com", "purpose": "register"}`（`purpose` 可选，默认 `register`）
   - 响应 `200`：`{"ok": true, "sent": true, "cooldown_seconds": 60, "expires_in": 300}`
4. **`POST /api/auth/register`**
   - 请求：`{"username": "alice", "email": "alice@example.com", "password": "<6..128 chars>", "verification_code": "123456"}`（兼容 `email_code` 字段名；**忽略或拒绝任何 `role` 字段**）
   - 响应 `201`：返回与 `/login` 一致的令牌 + `user` 视图（或按前端配置自动建立首会话）。
5. **`POST /api/auth/login`**
   - 请求：`{"identifier": "alice_or_email", "password": "<secret>"}`（兼容 `username` / `email` 字段名）
   - 响应 `200`：
     ```json
     {
       "access_token": "<HS256 JWT>",
       "token_type": "Bearer",
       "expires_in": 1800,
       "expires_at": 1797150000,
       "session_id": "550e8400-e29b-41d4-a716-446655440000",
       "refresh_token": null,
       "user": {
         "id": "1001",
         "username": "alice",
         "email": "alice@example.com",
         "roles": ["user"],
         "permissions": [],
         "status": "active",
         "created_at": "2026-12-13T08:00:00Z"
       }
     }
     ```
6. **`POST /api/auth/refresh`**
   - 请求：Web 端空体（读 `agent_refresh` Cookie）；Android 端 `{"refresh_token": "<token>"}`。
   - 响应 `200`：同 `/login` 响应结构（签发新 Access Token 并轮换 Refresh Token）。
7. **`GET /api/auth/me`**
   - 响应 `200`：上述 `user` 对象（实时合并 `roles` 与 `permissions`）。
8. **`PATCH /api/auth/profile`**
   - 请求：`{"username": "alice_new", "email": "new@example.com", "verification_code": "654321"}`（修改 `email` 时必须提供 `purpose=change_email` 的有效验证码）
   - 响应 `200`：更新后的 `user` 对象。
9. **`POST /api/auth/change-password`**
   - 请求：`{"current_password": "<old>", "new_password": "<new 6..128 chars>"}`
   - 响应 `200`：`{"ok": true, "revoked_other_sessions": 2}`

### 4.3 关键错误码表

| HTTP 状态码 | 错误码 `code` | 触发场景 |
|---|---|---|
| `400` | `INVALID_JSON` / `INVALID_INPUT` | 请求体非法、用户名 <2 字符或密码 <6 字符 |
| `400` | `INVALID_VERIFICATION_CODE` | 邮箱验证码不存在、已过期、输错或累计输错 5 次已作废 |
| `401` | `INVALID_CREDENTIALS` | 账号不存在、密码错误或账号已禁用（登录接口统一文案防枚举） |
| `401` | `INVALID_TOKEN` | Bearer JWT 缺失、签名无效、算法非 HS256、`iss` 不匹配或已过期 |
| `401` | `SESSION_REVOKED` | 会话已撤销、已过绝对有效期或账号已被禁用 |
| `401` | `INVALID_REFRESH_TOKEN` | Refresh Token 缺失、超长（>128）或摘要不存在 |
| `401` | `REFRESH_REUSED` | 检测到已消费 Refresh Token 重放，服务端已自动撤销整个会话家族 |
| `403` | `REGISTRATION_DISABLED` | 管理员已关闭 `system.settings.registration_enabled` |
| `403` | `PERMISSION_DENIED` | 已登录但缺少目标接口所需的 RBAC 权限码或 Origin 校验不通过 |
| `409` | `USERNAME_ALREADY_EXISTS` / `EMAIL_ALREADY_EXISTS` | 用户名或邮箱已被占用 |
| `422` | `INVALID_EMAIL` | 邮箱格式不合法或超过 255 字符 |
| `429` | `RATE_LIMITED` / `EMAIL_CODE_COOLDOWN` | 触发滑动窗口限流或 60s 发码冷却（响应头附 `Retry-After`） |
| `502` / `503` | `MAIL_SEND_FAILED` / `EMAIL_CODE_UNAVAILABLE` | 发信池全部账号投递失败或 Redis 不可用 |

---

## 5. 关键流程、状态机与边界红线

### 5.1 核心状态机

#### 会话与 Refresh Token 家族状态机
```
[Login Success]
   │  Tx: INSERT identity.sessions (revoked_at=NULL, expires_at=now+refresh_days)
   │      INSERT identity.refresh_tokens (token_hash=SHA256(rt0), used_at=NULL)
   ▼
[ACTIVE] ──── POST /refresh (rt_i, used_at IS NULL, now < expires_at) ────▶ [ROTATED]
   │          Tx: SELECT session FOR UPDATE
   │              UPDATE refresh_tokens SET used_at=now WHERE token_hash=SHA256(rt_i)
   │              INSERT refresh_tokens (token_hash=SHA256(rt_{i+1}))
   │              UPDATE sessions SET last_seen_at=now, ip, ua
   │
   ├── POST /refresh 收到 used_at IS NOT NULL (重放攻击!) ────────────────▶ [REVOKED] (401 REFRESH_REUSED)
   │          Tx: UPDATE sessions SET revoked_at=now + NOTIFY auth_session_revoked
   │          Redis: SET session:{sid} "revoked" EX jwt_ttl
   │
   ├── POST /logout 或 管理员强制下线 ───────────────────────────────────▶ [REVOKED]
   └── now >= expires_at ───────────────────────────────────────────────▶ [EXPIRED] → 定时批清理
```

#### 注册验证码状态机
`IDLE` → (`SET NX EX 60` 抢占冷却锁) → `SENDING` → (SMTP 成功 → 写入 `email_code` TTL 300s，清 `attempts`) → `PENDING_VERIFY` → (输错 <5 次保留；输错 =5 次删除作废；校验成功原子消费删除) → `CONSUMED`；若 `SENDING` 阶段 SMTP 失败则立即 `DEL email_cooldown` 回到 `IDLE`。

### 5.2 现役 Rust / React 代码落点

- **Rust 后端**：
  - `crates/gateway-server/src/domains/auth/http.rs`：`/api/auth/*` 全部 HTTP 路由处理器（登录、注册、发码、查重、刷新、登出、个人资料与改密）。
  - `crates/gateway-server/src/domains/auth/service/{mod,tokens,types}.rs`：`AuthService` 业务逻辑、双令牌签发与单次轮换状态机。
  - `crates/gateway-server/src/domains/auth/pg.rs` & `store.rs`：`UserStore`、`SessionStore`、`RbacStore` 抽象与 PostgreSQL 实现。
  - `crates/gateway-server/src/core/crypto/` & `core/aes_gcm.rs`：JWT、SEC-01 与 SEC-02 密码学原语。
- **React 前端（`frontend/src/features/auth/`）**：
  - 统一通过 `shared/api/http.ts` 自动注入 `Authorization`、`X-Client-Pubkey` 与 401 单飞刷新重试。

### 5.3 并发与安全红线
1. **严禁公开注册提权**：`POST /api/auth/register` 严禁读取客户端传入的 `role` 字段，强制写入 `user` 角色；管理员仅允许通过 `BOOTSTRAP_ADMIN_*` 或数据库/已有管理员授权。
2. **禁止泄露真实凭据与明文令牌**：日志、错误详情、API 响应中严禁出现明文密码、Refresh Token 原始值、SMTP 密码或 `APP_SECRET_KEY`；`identity.refresh_tokens` 仅存 SHA-256 摘要。
3. **密码格式统一与防时序侧信道**：口令比对强制使用 `constant_time_eq`；登录时若用户不存在或已禁用，必须执行等价耗时的 dummy 解密，且统一返回 `401 INVALID_CREDENTIALS`。
4. **可信反代边界**：仅当 TCP 直连 peer 为回环或私网（`10.0.0.0/8`、`172.16.0.0/12`、`192.168.0.0/16`、`fc00::/7`）时才采信 `X-Real-IP` / `X-Forwarded-For` 末跳，防止直连客户端伪造 IP 绕过限流。
5. **Refresh 轮换并发锁**：同一会话的并发刷新必须通过 `SELECT ... FROM identity.sessions WHERE id = $1 FOR UPDATE` 串行化，杜绝竞态双签或误杀重放。

---

## 6. 验收标准与测试矩阵

| 层级 | 测试场景 | 预期结果 |
|---|---|---|
| **单元测试** | SEC-01 加解密与多版本兼容（`pwd:v1:`、`aesgcm$`、`sec01:v1:`） | 三种格式均能正确解密，篡改密文/Tag 返回 `AuthenticationFailed`，重加密后升级为当前 `active_key_version` |
| **单元测试** | JWT 签发与校验（过期、篡改签名、非法 `alg: none`、错误 `iss`） | 全部返回对应 `CryptoError` / `401 INVALID_TOKEN` |
| **单元测试** | 验证码冷却锁、5 次输错熔断、SMTP 失败释放冷却锁 | 60s 内重复请求返 `429`；输错 5 次后即使第 6 次输对也返 `400`；SMTP 报错后可立即重试 |
| **单元测试** | 公开注册传入 `{"role": "admin"}` | 请求被强制降级为 `user` 角色（或拒绝非法字段），`user.roles` 不含 `admin` |
| **集成测试（PG+Redis）** | 登录 → `identity.sessions` & `refresh_tokens` 落库 → 正常轮换 → 旧 token 重放 | 正常轮换签发新双令牌且旧记录写 `used_at`；重放旧 token 返回 `401 REFRESH_REUSED` 且同会话后续所有 Access JWT 立即 `401 SESSION_REVOKED` |
| **集成测试（PG+Redis）** | 管理员禁用账号或撤销会话 → Redis 写入 `revoked` → 正在推送的 SSE 流 | 普通请求立即 `401 SESSION_REVOKED`；已建连 SSE 在通知到达（或 ≤10s 兜底）内主动关闭 |
| **集成测试（PG+Redis）** | RBAC 两层缓存命中与写后失效 | 修改用户角色或角色权限后，`/api/auth/me` 与受保护接口在毫秒级反映最新权限，Redis 故障时自动回源 PG |
| **集成测试（PG）** | 发信邮箱池故障转移 | 优先级 1 的 SMTP 账号连接失败时记录 `last_error` 并自动切换至优先级 2 账号完成投递 |
| **端到端测试（Web+Android）** | 注册开关关闭 → 注册被拒；开启 → 查重 → 发码 → 注册 → 登录 → Access 过期静默刷新 → 改密踢下线其他设备 → 登出 | Web Cookie 不暴露给 JS、Android 通过 Body 刷新成功、改密后另一端设备自动跳转登录页 |
