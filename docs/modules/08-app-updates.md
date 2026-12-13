# 08 · Android 应用更新发布模块设计文档

> **文档状态**：设计基线（2026-12-13）  
> **对照依据**：历史源码 `f5a4fd9`（`backend/app/modules/app_updates/{router,service}.py`）、数据库基线 `deploy/migrations/001_schema.sql`（`system.app_releases`）、当前 Rust 实现（`crates/gateway-server/src/{updates,http,lib,streams}.rs`）

---

## 1. 模块定位与边界

### 1.1 核心职责
Android 应用更新发布模块负责打通 `repo-android` CI 构建流水线与终端 Android App 之间的自动化发版闭环：
1. **Webhook 安全接收**：接收来自 GitHub Actions 或 Gitee 镜像发布流水线的发版回调，执行防时序攻击验签（HMAC-SHA256 签名 + 时间戳防重放，兼容 `X-Webhook-Secret` 过渡校验）。
2. **可信下载源白名单治理**：严格校验 APK 下载地址必须为 `https://`，阻断 userinfo `@` 欺骗、非标准端口与非法跳转，仅放行受信任的 GitHub / Gitee 官方发行域。
3. **版本持久化与历史追踪**：将每次合法发版幂等落库至 PostgreSQL `system.app_releases`（按 `(platform, version_code)` 唯一约束去重），并缓存最新版本元数据至 Redis。
4. **客户端更新检查与强更策略**：向 Android 客户端提供免登录/已登录均可调用的更新检查接口，根据客户端上报的 `current_version_code` 计算是否存在更新以及是否命中**跨版本强制更新策略**（`mandatory`）。
5. **实时新版本广播**：发版落库后向统一 Redis Streams `stream:system:updates` 写入 `android_release` 事件，支持在线客户端通过 SSE `Last-Event-ID` 断线续传实时弹窗提示。

### 1.2 不做什么（边界声明）
- **不负责 APK 编译、签名与二进制文件托管**：APK 构建与签名由独立仓库 `repo-android` 的 CI 流水线完成，产物托管于 GitHub Release / Gitee Release，本模块仅存储元数据与 SHA-256 摘要，不中转大体积 APK 下载流量。
- **不承担 Web 前端版本发布**：Web 端版本校验由 `docs/deploy-contract.md` 定义的 `<meta name="app-git-sha">` 与 `GET /health` 负责。
- **不替代操作系统应用安装器**：本模块只提供可验证的下载 URL、`sha256` 校验值与 `mandatory` 策略，APK 落盘校验与安装引导由 Android 客户端执行。

### 1.3 对外提供的 Rust Trait / Service 接口与跨模块依赖

| 组件 | 定位 | 核心方法 / 职责 |
| :--- | :--- | :--- |
| `ReleaseStore`（trait） | 发版元数据仓储抽象（当前仅 `InMemoryReleaseStore`，目标补齐 `PgReleaseStore`） | `save_release`（幂等 UPSERT）、`latest_release(platform)`、`list_releases(platform, limit)`、`has_mandatory_between(platform, from_version_code, to_version_code)` |
| `UpdateService`（struct） | 发版领域服务 | `ingest_android_webhook(...)`（验签 + 域名白名单 + SHA-256 校验 + 落库 + 写流）、`check_update(current_version_code)`、`latest_release()`、`list_releases(limit)` |
| `validate_trusted_release_url`（fn） | 下载源白名单纯函数 | 强制 HTTPS、拦截 `@` / `\` / 非 443 端口、校验精确域名白名单 |

**跨模块依赖**：
- 依赖 `crypto`（`constant_time_eq`、`hmac_sha256`、`unix_now_secs`）；
- 依赖 `streams`（`EventStreamHub::publish_android_release` 写入 `stream:system:updates`）；
- 依赖 `infra`（PG `system.app_releases` 持久化与 Redis 最新版本热缓存）。

---

## 2. 历史实现继承与现状缺口对照

| 能力项 | 历史 `f5a4fd9` 实现依据 | 当前 Rust 实现现状（`updates.rs` / `http.rs`） | 现状缺口与待补齐细节 |
| :--- | :--- | :--- | :--- |
| **发版记录持久化** | `app_updates/service.py`：仅保存在进程内存 + Redis（30 天 TTL），无数据库表落盘，Redis 清空或过期后历史发版全部丢失 | `lib.rs` 仅装配 `InMemoryReleaseStore`，进程重启后发版记录立即清空；`001_schema.sql` 已建 `system.app_releases` 表但尚未接入 | **严重缺口**：需实现 `PgReleaseStore`，按 `(platform, version_code)` 幂等 `INSERT ... ON CONFLICT DO UPDATE` 落库，并结合 Redis 缓存加速高频查询 |
| **Webhook 鉴权与防重放** | `app_updates/service.py`：仅校验静态共享密钥请求头 `X-Webhook-Secret`（`hmac.compare_digest` 比对 `DEPLOY_SECRET`） | `updates.rs`：使用 `constant_time_eq` 比对 `X-Webhook-Secret` 与环境变量 `ANDROID_WEBHOOK_SECRET` | **安全缺口**：<br>1. 缺少基于请求体原文的 **HMAC-SHA256 签名校验**（`X-Webhook-Signature-256: sha256=<hex>`）与 `X-Webhook-Timestamp`（±300s 窗口防重放）；<br>2. 需在过渡期支持 `X-Webhook-Signature-256` 优先，显式配置开关兼容旧 CI 的 `X-Webhook-Secret` |
| **可信下载源白名单** | `_ALLOWED_APK_HOSTS` 仅含 3 个 GitHub 域名：`github.com`、`objects.githubusercontent.com`、`release-assets.githubusercontent.com` | `TRUSTED_GITHUB_HOSTS` 扩展至 4 个 GitHub 域名（新增 `raw.githubusercontent.com`），并增加 `@` / `\` / 非 `:443` 端口反欺骗校验 | **业务缺口**：国内网络环境下需支持 **Gitee Release 可信下载源**（`gitee.com`），并允许通过只读环境变量 `ANDROID_TRUSTED_RELEASE_HOSTS` 追加受信任域名（默认内置 GitHub 4 域 + `gitee.com`），严禁通配符放行 |
| **强更策略（`mandatory`）与跨版本检查** | 历史 `AndroidReleasePayload` 无 `mandatory` 字段，客户端只能比对 `build_number` | `001_schema.sql` 已定义 `mandatory boolean NOT NULL DEFAULT false`，但 `updates.rs` 的 `AndroidRelease` 与 HTTP 请求/响应均未透传 `mandatory`，也未支持按 `current_version_code` 判定 | **核心缺口**：<br>1. Webhook 与响应补齐 `mandatory: bool` 字段；<br>2. 新增 `GET /api/updates/android/check?current_version_code=<n>`，自动计算 `update_available` 与跨版本强更 `force_update`（若区间 `(current, latest]` 内任意版本 `mandatory=true`，则必须强更） |
| **字段命名与双路径兼容** | 历史路由 `/api/app/android-release/{webhook,latest,events}`，字段为 `build_number`、`version_name`、`apk_url`、`sha`、`notes` | `http.rs` 已同时兼容 `/api/updates/android/*` 与 `/api/app/android-release/*` 双路径，但仅解析新字段 `version`、`version_code`、`download_url`、`sha256`、`release_notes` | **兼容性缺口**：若旧版 Android 客户端或历史 CI 仍发送 `version_name`/`build_number`/`apk_url`，当前会触发 `400 INVALID_PAYLOAD`；需在文档明确统一契约并在解析层明确兼容或拒绝策略 |
| **实时推送与断线续传** | `app_updates/router.py`：`GET /api/app/android-release/events` 通过 Redis Pub/Sub 唤醒 SSE，带 25s keepalive 与会话吊销守卫 | `http.rs`：`GET /api/streams/updates` 消费 Redis Streams `stream:system:updates`，支持 `Last-Event-ID` 断线续传，但为一次性重放关闭连接而非长连接 SSE，且未鉴权 | **运行缺口**：`/api/streams/updates` 需补齐长连接阻塞推送（`XREAD BLOCK`）+ 25s 心跳保活，并明确鉴权策略（登录态可选或绑定 Token 吊销守卫） |

---

## 3. 数据模型与存储映射

### 3.1 PostgreSQL 表：`system.app_releases`（`deploy/migrations/001_schema.sql`）

| 列名 | 类型与约束 | 说明 |
| :--- | :--- | :--- |
| `id` | `uuid PRIMARY KEY DEFAULT gen_random_uuid()` | 发版记录唯一 ID |
| `platform` | `varchar(32) NOT NULL DEFAULT 'android' CHECK (platform IN ('android'))` | 目标平台（当前冻结为 `android`） |
| `version` | `varchar(64) NOT NULL CHECK (length(btrim(version)) > 0)` | 语义化版本号（如 `2.1.0`） |
| `version_code` | `integer NOT NULL CHECK (version_code > 0)` | 单调递增构建号（Android `versionCode`） |
| `download_url` | `text NOT NULL CHECK (download_url LIKE 'https://%')` | 受信任的 HTTPS APK 下载链接 |
| `sha256` | `varchar(64)` | APK 文件 64 位小写十六进制 SHA-256 摘要（应用层强制校验必填 64 hex） |
| `release_notes` | `text NOT NULL DEFAULT ''` | 发版更新说明（Markdown / 纯文本，应用层上限 4000 字符） |
| `mandatory` | `boolean NOT NULL DEFAULT false` | 是否为强制更新基线版本 |
| `published_at` | `timestamptz NOT NULL DEFAULT now()` | 发版时间（UTC） |
| `created_at` | `timestamptz NOT NULL DEFAULT now()` | 落库时间 |

**索引**：
- `ux_app_releases_platform_version_code`：`UNIQUE (platform, version_code)` —— 保证同一构建号重复回调时幂等覆盖，不产生脏记录。
- `ix_app_releases_platform_latest`：`(platform, version_code DESC, published_at DESC)` —— 加速最新版本查询与区间强更扫描。

### 3.2 Redis 资源命名

| 资源类型 | 键 / Stream 名称 | TTL / 策略 | 用途 |
| :--- | :--- | :--- | :--- |
| 最新版本热缓存 | `{prefix}:sys:app_release:android:latest` | 86400s（发版写入后主动更新/失效） | 降低客户端启动高频检查对 PG 的压力 |
| 发版广播流 | `stream:system:updates`（`EventKind::AndroidRelease`） | `XTRIM MAXLEN ~ 1000` | 推送最新发版元数据，支持 `Last-Event-ID` 断线续传 |

---

## 4. Web & Android 统一接口契约

### 4.1 路由清单与鉴权要求

| 方法与路径 | 调用方 | 鉴权方式 | 说明 |
| :--- | :--- | :--- | :--- |
| `POST /api/updates/android/webhook`（兼容 `/api/app/android-release/webhook`） | GitHub Actions / Gitee CI | **HMAC-SHA256 签名**（`X-Webhook-Signature-256` + `X-Webhook-Timestamp`）或过渡期 `X-Webhook-Secret` | 接收新版本发布并广播 |
| `GET /api/updates/android/latest`（兼容 `/api/app/android-release/latest`） | Android 客户端 / Web 官网下载页 | **免鉴权**（允许登录前展示最新版本与下载入口） | 返回最新一条已发布版本元数据 |
| `GET /api/updates/android/check` | Android 客户端 | **免鉴权** | 传入 `?current_version_code=<int>`，返回是否需更新及是否强更 |
| `GET /api/console/app-releases` | Web 管理员控制台 | Bearer JWT + `system:settings:write` | 查询历史发版列表（默认最近 20 条）或调整某版本 `mandatory` 标记 |
| `GET /api/streams/updates` | Android / Web 客户端 | Bearer JWT（支持 `Last-Event-ID` 请求头） | 订阅 `android_release` 实时推送事件 |

### 4.2 Webhook 请求头与载荷契约

**推荐安全请求头（目标标准）**：
- `X-Webhook-Timestamp`: Unix 秒级时间戳（与服务端时钟偏差必须 `<= 300s`，防重放）。
- `X-Webhook-Signature-256`: `sha256=<hex(HMAC-SHA256(ANDROID_WEBHOOK_SECRET, "{timestamp}.{raw_body}"))>`。
- `X-Webhook-Secret`: 兼容旧版 CI 的静态共享密钥头（仅在未传 `X-Webhook-Signature-256` 且未开启严格 HMAC 模式时回退校验，常量时间比对）。

**请求体（JSON）**：
```json
{
  "version": "2.1.0",
  "version_code": 210,
  "download_url": "https://github.com/<org>/<repo>/releases/download/v2.1.0/app-release.apk",
  "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
  "release_notes": "修复语音断线重连问题",
  "mandatory": false
}
```

**成功响应（`201 Created`）**：
```json
{
  "id": "550e8400-e29b-41d4-a716-446655440000",
  "platform": "android",
  "version": "2.1.0",
  "version_code": 210,
  "download_url": "https://github.com/<org>/<repo>/releases/download/v2.1.0/app-release.apk",
  "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
  "release_notes": "修复语音断线重连问题",
  "mandatory": false,
  "published_at": "2026-12-13T08:00:00Z"
}
```

### 4.3 客户端更新检查响应（`GET /api/updates/android/check?current_version_code=200`）

```json
{
  "update_available": true,
  "force_update": true,
  "latest": {
    "version": "2.1.0",
    "version_code": 210,
    "download_url": "https://gitee.com/<org>/<repo>/releases/download/v2.1.0/app-release.apk",
    "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    "release_notes": "包含安全补丁与协议升级",
    "mandatory": false,
    "published_at": "2026-12-13T08:00:00Z"
  }
}
```

### 4.4 标准错误码

| HTTP 状态码 | 错误码 | 触发场景 |
| :--- | :--- | :--- |
| `400` | `INVALID_JSON` / `WEBHOOK_ERROR` | JSON 非法、`version` 为空、`version_code <= 0`、`sha256` 非 64 位十六进制 |
| `400` | `UNTRUSTED_DOWNLOAD_URL` | 非 HTTPS、含 `@`/`\`、非 `:443` 端口、域名不在 GitHub/Gitee 可信白名单 |
| `401` | `INVALID_WEBHOOK_SECRET` | 缺少鉴权头、HMAC-SHA256 验签失败或时间戳超出 ±300s 防重放窗口 |
| `404` | `NO_RELEASE` | 尚未发布任何 Android 版本 |
| `503` | `WEBHOOK_DISABLED` | 服务端未配置 `ANDROID_WEBHOOK_SECRET`（Fail-Closed，严禁无密钥放行） |

---

## 5. 关键流程、状态机与边界红线

### 5.1 目标代码文件拆分落点

**Rust 后端（`crates/gateway-server/src/updates/`）**：
- `mod.rs`：`AndroidRelease`、`UpdateCheckResult`、`UpdateError`、`UpdateService` 对外门面。
- `webhook.rs`：HMAC-SHA256 + 时间戳防重放验签、静态密钥过渡校验、可信下载源白名单（GitHub 4 域 + `gitee.com` + 可选配置追加）。
- `pg_store.rs`：`PgReleaseStore` 实现（落库 `system.app_releases`、幂等 UPSERT、区间强更查询）及 Redis 最新版本缓存。
- `policy.rs`：跨版本强更判定纯函数与版本回退保护逻辑。

### 5.2 Webhook 接收与广播流程
1. **Fail-Closed 开关检查**：若 `ANDROID_WEBHOOK_SECRET` 未配置，立即返回 `503 WEBHOOK_DISABLED`。
2. **验签与防重放**：
   - 存在 `X-Webhook-Signature-256` 时，必检 `X-Webhook-Timestamp` 距当前 UTC 时间差 `<= 300s`，对原始请求体字节流计算 `HMAC-SHA256(secret, "{ts}.{raw_body}")` 并与签名头常量时间比对；
   - 未传签名头且兼容模式开启时，校验 `X-Webhook-Secret` 常量时间相等。
3. **下载源与摘要校验**：
   - `download_url` 必须以 `https://` 开头，Authority 不得含 `@`、`\`，仅允许省略端口或显式 `:443`，精确匹配白名单（`github.com`、`objects.githubusercontent.com`、`release-assets.githubusercontent.com`、`raw.githubusercontent.com`、`gitee.com`），且 Path 非空（长度 > 1）；
   - `sha256` 必须为 64 位 ASCII 十六进制字符，统一归一化为小写存储。
4. **幂等落库与版本单调性**：
   - 执行 `INSERT INTO system.app_releases (...) ON CONFLICT (platform, version_code) DO UPDATE ...`；
   - 刷新 Redis 最新版本缓存（仅当本次 `version_code >= cached.version_code` 时更新缓存与广播，防止重放旧版本 Webhook 触发降级误报）。
5. **实时事件广播**：
   - 调用 `EventStreamHub::publish_android_release(...)` 写入 `stream:system:updates`，事件类型 `android_release`。

### 5.3 跨版本强制更新（`mandatory`）判定规则
设客户端当前构建号为 `C`，服务端最新版本构建号为 `L`：
- 当 `L <= C` 时：`update_available = false`，`force_update = false`。
- 当 `L > C` 时：`update_available = true`；查询数据库是否存在满足 `platform = 'android' AND version_code > C AND version_code <= L AND mandatory = true` 的记录：
  - 若存在（即使 `L` 本身 `mandatory = false`，但中间某版本如 `v2.0.5` 包含破坏性协议变更标记为 `mandatory = true`），则 **`force_update = true`**；
  - 否则 `force_update = false`（客户端展示可忽略的常规更新提示）。

### 5.4 安全红线
- **客户端下载校验红线**：Android 客户端下载完 APK 后必须本地计算 SHA-256 并与服务端返回的 `sha256` 逐字节比对，不一致必须立即删除临时文件并拒绝调起系统安装器。
- **严禁通配符域名白名单**：禁止使用后缀匹配（如 `*.github.com` 或 `contains("github.com")`），必须解析标准 Host 后精确查表，防止 `github.com.evil.com` 绕过。

---

## 6. 验收标准与测试矩阵

| 层级 | 测试用例 / 场景 | 预期结果 |
| :--- | :--- | :--- |
| **单元测试（Rust）** | Webhook 验签：未配置密钥 / 错误密钥 / 错误 HMAC / 过期时间戳（>300s）/ 合法 HMAC | 依次返回 `503 WEBHOOK_DISABLED`、`401`、`401`、`401`、`201` |
| **单元测试（Rust）** | 可信下载源校验：`http://github.com/...`、`https://github.com.evil.com/...`、`https://evil.com@github.com/...`、`https://github.com:8443/...`、`https://gitee.com/org/repo/releases/download/v2.1.0/app.apk` | 前 4 项全部返回 `400 UNTRUSTED_DOWNLOAD_URL`；合法 GitHub 与 Gitee 链接放行 |
| **单元测试（Rust）** | 跨版本强更策略：已发布 `v200(false)`、`v205(true)`、`v210(false)` | 客户端 `C=200` 检查返回 `update_available=true, force_update=true`；客户端 `C=205` 检查返回 `update_available=true, force_update=false`；客户端 `C=210` 返回 `update_available=false` |
| **集成测试（PG + Redis）** | 重复推送相同 `version_code=210` Webhook 后重启 `gateway-server` | `system.app_releases` 仅存 1 条记录（幂等 UPSERT）；重启后 `GET /api/updates/android/latest` 仍返回 `210` |
| **集成测试（SSE）** | 推送 `v210`、`v211` 后，携带 `v210` 的 `Last-Event-ID` 重连 `GET /api/streams/updates` | 精准补发 `v211` 的 `android_release` 事件帧，不重复发送 `v210` |
| **端到端验收（CI → Gateway → Android）** | 1. CI 触发带 HMAC 签名的 Webhook 推送新版本；<br>2. 在线 Android 客户端通过 SSE 收到弹窗，冷启动客户端通过 `/api/updates/android/check` 命中强更策略；<br>3. 客户端下载 APK 并完成 SHA-256 校验 | 全链路耗时 < 2s，强更弹窗不可跳过，篡改 APK 文件时客户端拒绝安装 |
