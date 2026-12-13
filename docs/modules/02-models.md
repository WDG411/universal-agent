# 02 模型目录与上游路由模块（Model Catalog & Upstream Routing）设计文档

> **文档版本**：2026-12-13  
> **基线对照**：历史基线 `f5a4fd9` × 数据库基线 `deploy/migrations/001_schema.sql` × 当前实现 `crates/gateway-server/src/{models,llm,pg_stores,http,crypto,lib}.rs` & `frontend/src/features/console/{ModelCatalogPanel,ModelConfigWorkspace,consoleApi}.*`

---

## 1. 模块定位与边界

### 1.1 核心职责
模型目录与上游路由模块是用户多模态模型资产的单一真相源与出站推理网关，负责管理用户自持平台连接（API Key 加密落库）、多模态模型条目、职责默认绑定、额度追踪、运行时热缓存以及真实上游协议路由。

- **零假模型铁律（Zero Fake Models）**：系统**严禁内置任何硬编码假模型、演示模型或占位回复**。新注册用户的模型目录初始严格为空；任何对话/嵌入/重排/语音推理在未配置可用模型或 API Key 时，必须显式返回错误（如 `400 NO_MODEL_CONFIGURED`），引导用户自行配置平台与密钥。
- **用户隔离的多平台与多模态目录**：按 `user_id` 隔离管理 `platforms`（支持 `ollama` / `dashscope` / `openai` / `deepseek` / `custom`）、`models`（支持 `chat` / `embedding` / `rerank` / `asr` / `tts` / `vision`）及 9 项系统职责绑定 `role_bindings`。
- **凭据安全与出站防护**：平台 `api_key` 落库强制 SEC-01 加密（`api_key_ciphertext bytea`），查询接口按需通过 SEC-02 `X-Client-Pubkey` 混合信封返回（缺公钥返回 `null`，非法公钥 `400 INVALID_CLIENT_PUBKEY`）；所有上游 `base_url` 执行出站 SSRF 校验。
- **多协议上游路由与连接探测**：按 Provider 策略组装真实上游请求（OpenAI 兼容流式 SSE、DeepSeek/DashScope 思考模式参数 `disable_thinking`、Ollama 原生参数、DashScope 原生 Cross-Encoder Rerank、Embedding 批量向量化），并提供平台/模型连接测试探测。
- **版本化运行时缓存与额度熔断**：通过 `model_catalog.revision` 单调递增版本号驱动进程内缓存热刷新，避免每次对话重复查库与解密；追踪免费额度消耗并在百炼返回 `403 AllocationQuota.FreeTierOnly` 时自动熔断标记。

### 1.2 明确边界（不做什么）
- **不负责对话历史落库、Agent Loop 编排与 RAG 检索逻辑**：对话与知识库模块仅通过本模块解析 `ResolvedModelTarget`（含协议策略、Base URL、解密后的 API Key 与生成参数）或调用上游客户端，不直接读写 `model_catalog.*` 表。
- **不负责知识库物理重建与语音克隆执行**：当向量模型 `catalog_id` 变更或删除模型前，本模块通过插件化的引用守卫（`ModelReferenceGuard`）与重建钩子（`ModelReindexHook`）回调 `knowledge` / `voice` 域，保持模块解耦。
- **不提供全局共享收费 API Key**：除用户自身配置的平台外，本模块不代管或分摊平台级商业 API Key（本地自托管免费 CosyVoice2 音色由 `voice` 模块独立治理）。

### 1.3 对外提供的 Rust Trait / Service 接口与跨模块依赖

#### 对外暴露的核心 Trait 与 Service（位于 `crates/gateway-server/src/models/` 与 `llm/`）
```rust
/// 1. 目录持久化抽象（PG 实现：PgModelCatalogStore；单测实现：InMemoryModelCatalogStore）
pub trait ModelCatalogStore: Send + Sync {
    // 目录版本行锁（写路径 FOR UPDATE，读路径 FOR SHARE）
    fn lock_revision(&self, user_id: &str, writable: bool) -> Result<u64, ModelCatalogError>;
    fn bump_revision_and_notify(&self, user_id: &str) -> Result<u64, ModelCatalogError>;

    // 平台 CRUD
    fn list_platforms(&self, user_id: &str) -> Result<Vec<ModelPlatform>, ModelCatalogError>;
    fn get_platform(&self, user_id: &str, platform_id: &str) -> Result<ModelPlatform, ModelCatalogError>;
    fn create_platform(&self, input: NewPlatform) -> Result<ModelPlatform, ModelCatalogError>;
    fn update_platform(&self, input: UpdatePlatform) -> Result<ModelPlatform, ModelCatalogError>;
    fn delete_platform(&self, user_id: &str, platform_id: &str, expected_model_ids: &[String]) -> Result<(), ModelCatalogError>;

    // 模型 CRUD 与额度更新
    fn list_models(&self, user_id: &str, include_disabled: bool) -> Result<Vec<UserModel>, ModelCatalogError>;
    fn get_model(&self, user_id: &str, model_id: &str) -> Result<UserModel, ModelCatalogError>;
    fn create_model(&self, model: UserModel) -> Result<UserModel, ModelCatalogError>;
    fn update_model(&self, model: UserModel) -> Result<UserModel, ModelCatalogError>;
    fn delete_model(&self, user_id: &str, model_id: &str) -> Result<(), ModelCatalogError>;
    fn increment_quota_used(&self, user_id: &str, model_ref: &str, delta: u64) -> Result<(), ModelCatalogError>;
    fn mark_quota_exhausted(&self, user_id: &str, model_ref: &str) -> Result<(), ModelCatalogError>;

    // 职责绑定
    fn list_role_bindings(&self, user_id: &str) -> Result<Vec<RoleBinding>, ModelCatalogError>;
    fn set_role_binding(&self, user_id: &str, role: &str, model_id: &str) -> Result<(), ModelCatalogError>;
}

/// 2. 跨领域引用守卫与向量重建钩子（Plugin Seam，继承自 f5a4fd9 reference_guard.py）
pub trait ModelReferenceGuard: Send + Sync {
    fn name(&self) -> &'static str;
    fn find_references(&self, user_id: &str, model_ids: &[String]) -> Result<Vec<ModelRefItem>, ModelCatalogError>;
    fn clear_references(&self, user_id: &str, model_ids: &[String]) -> Result<(), ModelCatalogError>;
}

/// 3. 目录应用门面（集成 revision 事务锁、运行时快照缓存、SEC-01/02 密钥管理、百炼同步）
pub struct UserModelCatalogService { /* ... */ }
// 关键公开方法：
// - get_console(user_id, include_secrets, client_pubkey) -> Result<ConsolePayload, ModelCatalogError>
// - get_metadata(user_id) -> Result<ModelMetaPayload, ModelCatalogError>
// - resolve_chat_target(user_id, requested_model_id_or_role) -> Result<(UserModel, UpstreamChatTarget), ModelCatalogError>
// - resolve_embedding_target(user_id, model_id) -> Result<(UserModel, UpstreamEmbeddingTarget), ModelCatalogError>
// - resolve_rerank_target(user_id, model_id) -> Result<(UserModel, UpstreamRerankTarget), ModelCatalogError>
// - test_connection(user_id, platform_id, model_id) -> Result<ProbeResult, ModelCatalogError>
// - import_bailian_models(user_id, platform_id, speech_only) -> Result<ImportBailianResult, ModelCatalogError>
// - get_bailian_quotas(user_id, platform_id, force_refresh) -> Result<BailianQuotasResult, ModelCatalogError>

/// 4. 上游多模态推理路由接口（crates/gateway-server/src/llm/）
pub trait LlmProviderAdapter: Send + Sync {
    fn stream_chat(&self, target: &UpstreamChatTarget, messages: &[LlmChatMessage], on_delta: &mut dyn FnMut(ChatStreamDelta)) -> Result<ChatCompletionSummary, UpstreamError>;
    fn embed(&self, target: &UpstreamEmbeddingTarget, texts: &[String]) -> Result<Vec<Vec<f32>>, UpstreamError>;
    fn rerank(&self, target: &UpstreamRerankTarget, query: &str, docs: &[String], top_n: usize) -> Result<Vec<RerankItem>, UpstreamError>;
}
```

#### 跨模块依赖方向
- **本模块依赖**：`auth`（获取 `AuthPrincipal.user_id`）、`crypto`（SEC-01 落库加密与 SEC-02 信封封装）、`pg`、`redis`（百炼配额缓存与目录变更通知）。
- **依赖本模块的下游**：`conversations`（解析 `chat` 目标并流式调用）、`knowledge`（解析 `embedding`/`rerank`/`document_repair`/`chunking_advisor` 目标，注册引用守卫与重建钩子）、`voice`（解析 `asr`/`tts` 目标，注册 `voice_profiles` 引用守卫）。

---

## 2. 历史实现继承与现状缺口对照

下表逐项核对 `f5a4fd9`（`backend/app/modules/models/*`、`backend/app/infra/llm/*`、`backend/app/infra/model_quota.py`、`frontend/src/features/models/*`）与当前 Rust/React 实现及 `001_schema.sql` 的状态差异。

| 能力项 | 历史基线 `f5a4fd9` 实现 | 当前 Rust/React 现状 | 状态 | 缺口与整改要点 |
|---|---|---|---|---|
| **平台与模型 PG 持久化 + 零假模型** | `model_catalog.{platforms,models,role_bindings,revision}` 全量按 `user_id` 隔离，无硬编码假模型 | `PgModelCatalogStore` 已对接 `platforms`/`models`/`role_bindings`，`InMemoryModelCatalogStore` 初始为空，无假模型 | **已基本实现** | 存在**历史遗留双轨**：`crates/gateway-server/src/models.rs`（旧全局 `ModelService`/`InMemoryModelStore`）仍在 `lib.rs:136` 挂载但无业务路由调用，需彻底清理合并，避免维护两套模型抽象。 |
| **SEC-01 API Key 加密落库** | `api_key_ciphertext bytea` 存 AES-256-GCM 密文；更换 `provider`/`base_url` 时强制重新输入或清除密钥（`MODEL_KEY_REENTRY_REQUIRED`） | `UserModelCatalogService` 已调用 `CipherEngine::encrypt_reversible` 存入 `api_key_ciphertext` | **部分实现** | 1) 更换 `provider` 或 `base_url` 时未强制要求重填/清除 API Key（存在将旧密钥误发往新地址的凭据泄露风险）；2) `handle_model_update`（`http.rs:1396`）在前端仅传 `{id, enabled}` 开关模型时，会把 `display_name`/`upstream_name`/`platform_id` 覆盖为空字符串导致 SQL 报错，需改为支持部分更新或独立 toggle 路由。 |
| **SEC-02 可选信封下发** | `GET /api/models/list?include_secrets=true\|false` + `X-Client-Pubkey`；`false` 剥离密文，`true` 时缺公钥返 `null`，非法公钥返 `400 INVALID_CLIENT_PUBKEY` | `handle_models_console_list` 已实现 `include_secrets=true` 时校验 `X-Client-Pubkey` 并用 `wrap_optional_secret` 封装 | **部分实现** | 默认行为偏差：历史基线默认 `include_secrets=true`（按 `X-Client-Pubkey` Fail-Closed），当前仅当 query 显式包含 `include_secrets=true` 时返回；前端编辑平台时未展示/回填加密后的 Key 或安全占位状态。需统一参数语义与前端调用。 |
| **出站 SSRF 校验与 Base URL 归一化** | `schemas.py` + `outbound_guard.py`：禁止 URL 含账密/query/fragment；生产环境拒绝回环/私网/链路本地/`.local`/`.internal`；自动补全裸主机 `https://`；百炼 `/api/v1` 或裸域自动归一化为 `/compatible-mode/v1`；请求前 DNS 解析后二次校验 IP | 当前 `pg_stores.rs` 与 `llm.rs` **完全无 SSRF 校验**，仅做 `trim`，直接将用户填写的 `base_url` 拼给 `curl` 发起请求 | **高危缺口（尚未迁移）** | 必须实现出站 SSRF 防护（写入口静态校验 + 请求前 DNS 解析 IP 校验，仅当 `provider == "ollama"` 且显式开启 `ALLOW_PRIVATE_OLLAMA` 或本地开发模式时允许私网回环），并补齐百炼 URL 自动归一化。 |
| **多 Provider 与多模态上游适配** | `strategies.py` + `rerank.py`：支持 Ollama（`num_predict`、`think=false`）、DashScope（Chat `enable_thinking=false`、Embedding、原生 Cross-Encoder Rerank、ASR/TTS/Vision）、OpenAI、DeepSeek；支持 `reasoning_content` 与 `content` 分离流式返回 | `llm.rs` 仅通过外部进程 `curl` 实现单一 OpenAI 兼容 `/chat/completions`，**忽略 `disable_thinking`**、无 Embedding/Rerank/Vision 客户端、将 `reasoning_content` 直接混拼进 `content`、**全量收集完再一次性返回 SSE（伪流式）** | **部分实现（核心缺口）** | 1) 改为真异步/流式逐帧推送 SSE（严禁等上游结束才吐字）；2) 分离 `reasoning_delta` 与 `text_delta`；3) 按 Provider 透传 `disable_thinking`（DashScope `extra_body.enable_thinking=false`、Ollama `think: false`）；4) 补齐 Embedding 与 DashScope 原生 Rerank 适配器。 |
| **`model_catalog.revision` 版本号与运行时缓存** | 每次写操作持 `revision` 行锁（`FOR UPDATE`），提交时 `version += 1` + `pg_notify('model_catalog_changed', user_id)`；读路径维护进程内 `ModelRegistry` 快照与单飞刷新锁 | 完全未使用 `model_catalog.revision` 表；每次 `/api/models/*` 与每次聊天都直查 PG 并重复解密 API Key | **尚未迁移** | 接入 `model_catalog.revision` 行锁序列化目录写操作，维护 `UserCatalogCache`（按 `user_id -> (version, Arc<UserCatalogSnapshot>)`），通过 PG `LISTEN` 或 Redis Pub/Sub 跨进程失效。 |
| **跨领域引用守卫与向量代际 `catalog_id`** | `reference_guard.py`：删除/停用/改类型前检查 `roles`、`knowledge_bases`、`ingestion_jobs`、`voice_profiles`，冲突返 `409 MODEL_IN_USE` 及结构化 `detail`；支持 `force=true` 级联清理；修改向量模型 `upstream_name/platform_id/dimensions` 时重置 `catalog_id = uuid4()` 并触发重建钩子 | `delete_platform`/`delete_model` 直接静默删除 `role_bindings` 和 `models`，无引用检查，不更新 `catalog_id`，未读取/返回 `catalog_id` | **尚未迁移** | 补齐 `ModelReferenceGuard` 机制、删除平台前 `model_ids` 防竞态核对（`MODEL_PLATFORM_MODELS_CHANGED`）、向量空间变更时刷新 `catalog_id` 并返回 `reindex_documents`。 |
| **百炼动态同步与免费额度追踪** | `bailian_service.py` + `bailian_catalog.py` + `model_quota.py`：一键导入百炼免费额度预设模型（严格大小写去重、初始化 `quota_total/unit/reset_policy/expires_at`）；查询百炼限流定价（Redis 缓存 30min + `force_refresh`）；运行期累加 `quota_used`，遇 `403 AllocationQuota.FreeTierOnly` 立即置 `quota_exhausted = true` | `http.rs:1145` 硬编码返回 `"quota_used":0,"quota_exhausted":false`；完全未迁移百炼一键导入、限流查询与额度熔断 | **尚未迁移** | 补齐 `models` 表额度 6 列读写、`quota_remaining` 计算字段、百炼导入与限流查询接口，以及上游调用后的异步额度记账与 `FreeTierOnly` 熔断。 |
| **模型连接测试 / 探测** | 历史基线通过百炼查询与实际对话暴露故障，缺少独立统一的「测试连接」按钮与探活接口 | 当前无连接测试接口 | **新增高价值能力** | 新增 `POST /api/models/test-connection`：支持按 `platform_id`（调 `/models` 或轻量探活）或 `model_id`（发最小 `max_tokens=1` 请求 / 单句 embed / 单条 rerank）验证连通性、延迟与鉴权状态，错误原样透传便于排障。 |
| **管理端路由权限缺陷** | 历史基线按 `user_id` 隔离个人模型目录，无无鉴权跨权风险 | `handle_admin_list_models` / `handle_admin_toggle_model`（`http.rs:1022,1043`）命名带 `/api/admin/models` 却未校验 `Admin` 权限且实际操作的是当前用户自己的模型 | **契约混乱** | 收敛统一路由：用户自管理全部走 `/api/models/*`；`/api/admin/models` 若保留则须校验 `console:access` 权限或明确废弃由前端统一迁移至 `/api/models/*`。 |

---

## 3. 数据模型与存储映射

### 3.1 PostgreSQL 表结构映射（`model_catalog` Schema，逻辑外键）

#### 1. `model_catalog.platforms`（用户模型平台表）
| 字段 | 类型与约束 | 说明 |
|---|---|---|
| `id` | `uuid PRIMARY KEY DEFAULT gen_random_uuid()` | 平台唯一 ID |
| `user_id` | `bigint NOT NULL`（逻辑外键 `identity.users.id`） | 归属用户，所有查询强制带 `WHERE user_id = $1` |
| `name` | `text NOT NULL`, `CHECK (length(btrim(name)) > 0)` | 平台自定义展示名 |
| `provider` | `text NOT NULL`, `CHECK (provider IN ('ollama', 'dashscope', 'openai', 'deepseek', 'custom'))` | 协议提供商标识 |
| `base_url` | `text`, `CHECK (base_url IS NULL OR length(btrim(base_url)) > 0)` | 可选自定义端点；为空时回退至 Provider 官方默认地址 |
| `api_key_ciphertext` | `bytea` | SEC-01 认证加密后的 API Key（UTF-8 密文字节）；`ollama` 可为空 |
| `created_at` / `updated_at` | `timestamptz NOT NULL DEFAULT now()` | 审计时间，触发器 `trg_platforms_touch_updated_at` |
- **索引**：`ix_platforms_owner_name (user_id, name, id)`。

#### 2. `model_catalog.models`（用户模型条目与额度表）
| 字段 | 类型与约束 | 说明 |
|---|---|---|
| `id` | `text PRIMARY KEY DEFAULT gen_random_uuid()::text` | 稳定内部模型键，供 `role_bindings`、知识库、会话引用 |
| `user_id` | `bigint NOT NULL`（逻辑外键 `identity.users.id`） | 归属用户 |
| `catalog_id` | `uuid NOT NULL UNIQUE DEFAULT gen_random_uuid()` | 向量代际标识；重名重建或变更维度/上游时刷新以隔离 Milvus 向量空间 |
| `display_name` | `text NOT NULL`, 非空检查 | 前端展示标签，可随时重命名 |
| `upstream_name` | `text NOT NULL`, 非空检查 | 实际透传给上游 API 的 `model` 字段 |
| `platform_id` | `uuid NOT NULL`（逻辑外键 `model_catalog.platforms.id`） | 所属平台 |
| `kind` | `text NOT NULL`, `CHECK (kind IN ('chat', 'embedding', 'rerank', 'asr', 'tts', 'vision'))` | 模型模态类型 |
| `enabled` | `boolean NOT NULL DEFAULT true` | 启用状态；`false` 从运行候选列表隐藏 |
| `temperature` | `double precision`, `CHECK (temperature BETWEEN 0 AND 2)` | 仅 `chat` 允许非空 |
| `max_tokens` | `integer`, `CHECK (max_tokens > 0)` | 仅 `chat` 允许非空 |
| `disable_thinking` | `boolean NOT NULL DEFAULT false` | 仅 `chat` 允许为 `true`（表约束 `ck_models_chat_params`） |
| `dimensions` | `integer`, `CHECK (dimensions > 0)` | 仅 `embedding` 必须非空（表约束 `ck_models_embedding_dims`） |
| `quota_total` | `bigint`, `CHECK (quota_total IS NULL OR quota_total >= 0)` | 初始免费总额度（`NULL` 表示不限/按量计费） |
| `quota_used` | `bigint NOT NULL DEFAULT 0`, `CHECK (quota_used >= 0)` | 累计已消耗额度 |
| `quota_unit` | `text`, `CHECK (quota_unit IS NULL OR quota_unit IN ('tokens', 'chars', 'seconds', 'calls'))` | 额度计量单位 |
| `quota_reset_policy` | `text`, `CHECK (quota_reset_policy IS NULL OR quota_reset_policy IN ('once', 'monthly'))` | 额度重置策略 |
| `quota_expires_at` | `timestamptz` | 一次性免费额度到期时间 |
| `quota_exhausted` | `boolean NOT NULL DEFAULT false` | 耗尽熔断标记 |
| `created_at` / `updated_at` | `timestamptz NOT NULL DEFAULT now()` | 触发器 `trg_models_touch_updated_at` |
- **约束与索引**：`ux_models_owner_platform_upstream_lower UNIQUE (user_id, platform_id, lower(upstream_name))`、`ix_models_platform (platform_id)`、`ix_models_owner_kind_id (user_id, kind, id)`。

#### 3. `model_catalog.role_bindings`（职责默认绑定表）
- 字段：`user_id bigint NOT NULL`、`role text NOT NULL`（约束枚举 9 项：`router`, `chitchat`, `normal`, `reviewer`, `query_expansion`, `embedding`, `rerank`, `document_repair`, `chunking_advisor`）、`model_id text NOT NULL`、`updated_at timestamptz`。
- 主键：`(user_id, role)`；索引：`ix_role_bindings_owner_model (user_id, model_id)`。

#### 4. `model_catalog.revision`（目录乐观版本与并发锁表）
- 字段：`user_id bigint PRIMARY KEY`、`version bigint NOT NULL DEFAULT 0 CHECK (version >= 0)`、`updated_at timestamptz`。
- 触发器：`identity.users` 插入后由 `initialize_model_catalog` 触发器自动幂等插入 `(NEW.id, 0)`。

### 3.2 Redis Key 设计与 TTL

| Redis Key 模式 | 数据结构 | TTL | 用途与一致性策略 |
|---|---|---|---|
| `{prefix}:bailian:quotas:{platform_id}` | String (JSON `BailianModelQuotaView[]`) | `1800s` (30min) | 缓存百炼平台实时限流与定价；平台/模型写操作触发 `DEL` 失效，前端可传 `force_refresh=true` 绕过 |
| `{prefix}:model_catalog:rev:{user_id}` | String (`u64` version) | `3600s` (1h) | 快速比对进程内 `UserCatalogCache` 是否过期，减少 PG 查询；写事务提交后更新并发布通知 |
| Pub/Sub Channel `model_catalog_changed` | Message (`"{user_id}:{version}"`) | 实时广播 | 多实例网关收到后失效或懒刷新对应 `user_id` 的内存快照（可与 PG `LISTEN model_catalog_changed` 择一或双活） |
| `{prefix}:rl:model-probe:{user_id}` | ZSET 滑动窗口 | `60s` | 限制连接测试接口 `POST /api/models/test-connection` 频率（每用户 20 次/分钟），防滥用网关做外网扫描 |

---

## 4. Web & Android 统一接口契约

所有模型目录接口均要求 **Bearer JWT 认证**，严格隔离到 `principal.user_id` 名下，不支持跨用户读取或修改。

### 4.1 路由总览

| HTTP 方法与路径 | 认证/安全头 | 说明 |
|---|---|---|
| `GET /api/models` | Bearer | 获取当前用户已启用的 `chat` 模型简洁列表（Web 对话选择器） |
| `GET /api/meta/models` | Bearer | 获取按职责分组的模型选项（`loaded_models`/`roles`/`role_options`/`model_labels`，Web & Android 通用） |
| `GET /api/models/list` | Bearer + 可选 `X-Client-Pubkey` | 模型控制台全量视图（Query：`include_secrets=true\|false`，默认 `false` 安全最小化，传 `true` 时按 SEC-02 封装 `api_key`） |
| `POST /api/models/platforms/create` | Bearer | 新增个人模型平台（SEC-01 加密 `api_key` + SSRF 校验） |
| `POST /api/models/platforms/update` | Bearer | 更新平台（更换 `provider`/`base_url` 时强制重填/清除 `api_key`） |
| `POST /api/models/platforms/delete` | Bearer | 删除平台（核对 `model_ids` 快照 + 引用守卫，支持 `force: true`） |
| `POST /api/models/platforms/import-bailian` | Bearer | 一键去重导入百炼免费额度全量模型 |
| `POST /api/models/platforms/import-bailian-speech` | Bearer | 仅导入百炼免费语音模型（ASR/TTS） |
| `POST /api/models/platforms/quotas` | Bearer | 查询百炼平台限流与定价（支持 `force_refresh`） |
| `POST /api/models/create` | Bearer | 新增模型条目（校验模态与参数互斥约束） |
| `POST /api/models/update` | Bearer | 更新模型（支持完整更新与局部开关 `enabled`；修改向量空间时刷新 `catalog_id`） |
| `POST /api/models/delete` | Bearer | 删除模型（引用守卫检查，支持 `force: true`） |
| `POST /api/models/set-role` | Bearer | 绑定或清空（`model_id: ""`）指定职责的默认模型 |
| `POST /api/models/test-connection` | Bearer | 探测指定平台或单个模型的上游连通性与延迟 |
| `POST /api/models/clear-local-voice-profiles` | Bearer | 清理关联某 TTS 模型的本地复刻音色记录 |

### 4.2 核心请求/响应字段契约

1. **`GET /api/models/list?include_secrets=false`**
   - 响应 `200`：
     ```json
     {
       "can_manage": true,
       "revision": 12,
       "platforms": [
         {
           "id": "uuid",
           "name": "我的 DeepSeek",
           "provider": "deepseek",
           "base_url": "https://api.deepseek.com/v1",
           "has_api_key": true,
           "api_key": null
         }
       ],
       "models": [
         {
           "id": "uuid-text",
           "catalog_id": "uuid",
           "display_name": "DeepSeek Chat",
           "upstream_name": "deepseek-chat",
           "platform_id": "uuid",
           "kind": "chat",
           "enabled": true,
           "temperature": 0.7,
           "max_tokens": 4096,
           "disable_thinking": false,
           "dimensions": null,
           "quota_total": null,
           "quota_used": 0,
           "quota_remaining": null,
           "quota_unit": null,
           "quota_reset_policy": null,
           "quota_expires_at": null,
           "quota_exhausted": false
         }
       ],
       "providers": [
         {
           "name": "deepseek",
           "label": "DeepSeek",
           "kinds": ["chat"],
           "requires_api_key": true,
           "default_base_url": "https://api.deepseek.com/v1"
         }
       ],
       "roles": [
         { "role": "normal", "label": "默认对话模型", "kind": "chat", "group": "graph", "model_id": "uuid-text" }
       ]
     }
     ```
2. **`POST /api/models/platforms/update`**
   - 请求：`{"id": "uuid", "name": "...", "provider": "dashscope", "base_url": "https://...", "api_key": "<省略保留 | null清除 | 非空替换>"}`
   - 响应 `200`：`{"ok": true, "reindex_documents": 0, "id": "uuid", "has_api_key": true}`
3. **`POST /api/models/test-connection`**
   - 请求：`{"platform_id": "uuid", "model_id": "可选"}`
   - 响应 `200`：`{"ok": true, "latency_ms": 248, "upstream_status": 200, "message": "连接正常"}`（失败返回 `200` 且 `ok: false` 携带 `error_code` 与 `message`，便于前端内联展示诊断）
4. **`POST /api/conversations/{id}/messages`（下游消费契约）**
   - 当用户未配置任何可用 `chat` 模型或所选模型平台缺少 API Key 时，必须立即返回 **`400 NO_MODEL_CONFIGURED`**（严禁降级到任何假模型）。

### 4.3 关键错误码表

| HTTP 状态码 | 错误码 `code` | 触发场景 |
|---|---|---|
| `400` | `NO_MODEL_CONFIGURED` | 发起对话/嵌入/重排时用户未配置可用模型或对应平台缺少 API Key |
| `400` | `INVALID_CLIENT_PUBKEY` | `include_secrets=true` 且携带了非法/弱/私钥格式的 `X-Client-Pubkey`（SEC-02 Fail-Closed） |
| `400` / `422` | `INVALID_PLATFORM` / `INVALID_BASE_URL` | Provider 不支持、URL 格式非法或命中出站 SSRF 黑名单 |
| `422` | `MODEL_API_KEY_REQUIRED` | 非 `ollama` 平台未提供 API Key |
| `422` | `MODEL_KEY_REENTRY_REQUIRED` | 修改平台 `provider` 或 `base_url` 时未重新输入或显式清除原有 `api_key` |
| `422` | `INVALID_MODEL_PROVIDER` / `INVALID_MODEL` | 平台不支持该 `kind`，或违反 `embedding` 维度 / `chat` 参数互斥约束 |
| `422` | `INVALID_ROLE_MODEL` | 职责绑定的模型不存在、已停用或 `kind` 与职责不匹配 |
| `404` | `MODEL_PLATFORM_NOT_FOUND` / `MODEL_NOT_FOUND` | 目标平台或模型不存在或不属于当前用户 |
| `409` | `MODEL_ALREADY_EXISTS` | 同一平台下已存在大小写相同的 `upstream_name` |
| `409` | `MODEL_IN_USE` | 删除/停用/变更类型时被职责、知识库、入库任务或复刻音色引用（附 `detail`） |
| `409` | `MODEL_PLATFORM_MODELS_CHANGED` | 删除平台时提交的 `model_ids` 与数据库实时列表不一致 |
| `429` | `RATE_LIMITED` | 连接探测或百炼查询超出频控阈值 |
| `502` | `UPSTREAM_LLM_ERROR` / `QUOTA_EXHAUSTED` | 上游推理报错或百炼返回 `403 AllocationQuota.FreeTierOnly`（同步标记耗尽） |

---

## 5. 关键流程、状态机与边界红线

### 5.1 关键流程与状态机

#### 目录写事务与版本刷新闭环（`catalog_mutation`）
```
[Write Request: create/update/delete platform/model/role]
   │
   ▼ 1. BEGIN TX + SELECT version FROM model_catalog.revision WHERE user_id=$1 FOR UPDATE
   ▼ 2. 执行业务校验（SSRF、模态兼容、引用守卫、KEY_REENTRY）
   ▼ 3. 执行 SQL 写入；若 embedding 空间变更 → 重置 catalog_id + 执行 ModelReindexHook
   ▼ 4. UPDATE model_catalog.revision SET version = version + 1 + NOTIFY model_catalog_changed
   ▼ 5. COMMIT TX
   ▼ 6. 刷新本进程 UserCatalogCache(user_id, new_version) + DEL Redis bailian:quotas:{pid}
```

#### 上游对话目标解析与额度状态机
1. **解析优先级**：显式 `requested_model_id`（精确匹配已启用 `chat` 模型的 `id` 或 `upstream_name`）→ 未指定时依次回退 `role_bindings['normal']` → `role_bindings['chitchat']` → 用户首个已启用 `chat` 模型 → 若仍为空则直接返回 `400 NO_MODEL_CONFIGURED`。
2. **模型额度生命周期**：`UNLIMITED`（`quota_total IS NULL`）| `ACTIVE`（`quota_used < quota_total && !quota_exhausted`）→（每次成功调用累加 `usage.total_tokens` 或中英经验估算 `(len+1)/2`）→ 若上游返回 `403 AllocationQuota.FreeTierOnly` 或达到上限，立即转入 `EXHAUSTED`（`quota_exhausted = true`）并在前端置红提示。

### 5.2 目标 Rust / React 代码文件拆分落点

- **Rust 后端（`crates/gateway-server/src/`）**：
  - `models/mod.rs`：删除旧全局 `models.rs` 死代码，导出 `UserModelCatalogService`、`ModelCatalogError`、常量与 DTO。
  - `models/store.rs` & `models/pg_store.rs`：`ModelCatalogStore` Trait、`PgModelCatalogStore`（含 `revision` 锁与额度 6 列）、`InMemoryModelCatalogStore`。
  - `models/cache.rs`：`UserCatalogCache`（按 `user_id` 缓存解密后的 `UserCatalogSnapshot` + 版本号校验 + 单飞刷新）。
  - `models/guard.rs`：`ModelReferenceGuard` Trait、`RoleBindingReferenceGuard` 与外部域插件注册表。
  - `models/ssrf.rs`：静态 URL 规则校验、百炼端点归一化、DNS 解析后私网/链路本地/保留 IP 拦截。
  - `models/bailian.rs`：百炼免费额度预设清单、一键导入、限流定价客户端与 Redis 缓存。
  - `llm/mod.rs` & `llm/{openai_compat,dashscope,ollama,rerank,probe}.rs`：多 Provider 策略实现、真流式 SSE 转发（分离 `reasoning` 与 `content`）、Embedding/Rerank 客户端与连接探测器。
  - `http/model_routes.rs`：拆出 `/api/models/*` 与 `/api/meta/models` 全部 HTTP 处理器。
- **React 前端（`frontend/src/features/models/`）**：
  - 从 `features/console/ModelCatalogPanel.tsx` 独立迁移至 `features/models/`，拆分为：`api.ts`（含 `useModelCatalog`、0ms 乐观更新职责绑定）、`PlatformEditor.tsx`（含连接测试与 SEC-02 密钥安全态）、`ModelEditor.tsx`（含 `temperature`/`max_tokens`/`disable_thinking`/`dimensions` 完整参数）、`CatalogTable.tsx`（含额度进度条与耗尽标记）、`BailianQuotaDialog.tsx`、`CatalogReferenceDialog.tsx`（`409 MODEL_IN_USE` 冲突引导与 `force` 确认）。

### 5.3 并发与安全红线
1. **零假模型红线**：任何代码路径（生产、预发、单测默认构造）均不得预置假模型或模拟 AI 文本回复；缺失模型/密钥必须显式报 `400 NO_MODEL_CONFIGURED`。
2. **换址防密钥外泄**：更新平台时若 `provider` 或 `base_url` 发生实质变化且请求体未显式携带 `api_key`（重填或 `null` 清除），必须返回 `422 MODEL_KEY_REENTRY_REQUIRED`，防止攻击者或误操作将原平台密钥发送到新 URL。
3. **SSRF 纵深防御**：必须在保存配置时校验 URL 合法性，并在实际发起出站 HTTP 请求前对解析后的目标 IP 再做一次私网/保留地址校验（防范 DNS Rebinding）；禁止 HTTP 3xx 自动重定向到内网。
4. **SEC-02 严格 Fail-Closed**：`GET /api/models/list` 返回的 `api_key` 在未传 `X-Client-Pubkey` 或 `include_secrets=false` 时必须为 `null`，严禁回退明文。
5. **跨租户强隔离**：所有 SQL 必须显式绑定 `user_id = $principal_id`，禁止仅凭 `platform_id` 或 `model_id` 越权读写或引用他人平台。

---

## 6. 验收标准与测试矩阵

| 层级 | 测试场景 | 预期结果 |
|---|---|---|
| **单元测试** | 零假模型断言：新建用户查询 `/api/models/list`、`/api/meta/models` 与发起对话 | 列表均为空；对话立即返回 `400 NO_MODEL_CONFIGURED`，无任何模拟回复 |
| **单元测试** | SSRF 校验器（`127.0.0.1`、`169.254.169.254`、`10.0.0.1`、`http://user:pass@host`、`foo.internal`、百炼裸域归一化） | 危险地址全部拒签返回 `422 INVALID_BASE_URL`；百炼 `/api/v1` 自动归一化为 `/compatible-mode/v1` |
| **单元测试** | 平台换址防密钥泄露 & 模型参数互斥约束 | 改 `base_url` 不重填 `api_key` 返 `422 MODEL_KEY_REENTRY_REQUIRED`；非 `chat` 传 `temperature` 或 `embedding` 缺 `dimensions` 返 `422` |
| **单元测试** | SEC-02 `GET /api/models/list?include_secrets=true` | 无 `X-Client-Pubkey` 时 `api_key: null`；弱/私钥头返 `400 INVALID_CLIENT_PUBKEY`；合法 SPKI 返 `enc:v1:...` |
| **单元测试** | 上游流式解析（`delta.content` + `delta.reasoning_content` + `usage` + 百炼 `FreeTierOnly`） | 正确分离思考流与正文流；遇到 `FreeTierOnly` 触发熔断标记 |
| **集成测试（PG+Redis）** | 并发修改同一用户目录 + `revision` 版本号递增 + 缓存热刷新 | 串行提交无丢写，`revision.version` 严格单调递增，多实例缓存感知新版本并淘汰旧解密快照 |
| **集成测试（PG）** | 删除被职责/知识库引用的模型 + 局部切换 `enabled` | 默认删除返 `409 MODEL_IN_USE` 附引用明细；`force=true` 级联清理成功；局部切换 `enabled` 不破坏 `display_name`/`upstream_name` |
| **集成测试（PG）** | 向量模型修改 `dimensions` → `catalog_id` 刷新 | `catalog_id` 变更为新 UUID，返回 `reindex_documents >= 0` |
| **端到端测试（Web+Android）** | 配置 DeepSeek/DashScope 平台 → 测试连接 → 添加模型（或百炼一键导入）→ 绑定 `normal` 职责 → 发起真流式对话 | 真逐字流式首包及时到达，额度计数正确增长；停用或删除模型后再次对话返回 `400 NO_MODEL_CONFIGURED` |
