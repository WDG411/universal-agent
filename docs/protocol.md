# 前后端通信协议规范（API & SSE & HITL）

> 本文档为 `agent-react` 前后端通信契约。
> 任何接口或事件变更必须按 **本文档 → 后端 `schemas` → 前端 `src/protocol/` → 具体实现** 的顺序同步更新。

---

## 1. 基础约定

- **接口前缀**：统一 `/api/<模块>/<动作>`，**不使用 `/v1` 版本前缀**（健康探针 `GET /health` 与 `GET /health/ready` 挂载在根路径）。
- **HTTP 方法**：采用 **RPC 风格，全站仅使用 `GET`（查询）和 `POST`（变更 / 流式执行）**，不使用 `PUT`、`PATCH`、`DELETE`。
- **本地地址与代理**：
  - 后端：`http://127.0.0.1:8000`
  - 前端：`http://127.0.0.1:5173`，Vite 将 `/api/*` 反向代理至后端 `http://127.0.0.1:8000`（后端同时保留本地 CORS 配置便于独立调试）。
- **字段命名**：JSON 请求体、响应体及 SSE 载荷统一使用 **`snake_case`**。
- **鉴权方式**：**JWT Bearer Token**。除注册、实时查重、发码、登录、刷新、登出和健康探针外，接口需携带请求头：
  ```http
  Authorization: Bearer <access_token>
  ```
- **归属隔离**：所有涉及 `thread_id`、`run_id`、`kb_id`、`doc_id` 的接口，后端必须校验资源归属于当前 JWT 解析出的用户。

---

## 2. 接口清单

### 2.0 系统健康探针（`health`）

| 方法与路径 | 请求参数 / Body | 响应核心字段 | 说明 |
| :--- | :--- | :--- | :--- |
| `GET /health` | — | `{ status: "ok", git_sha, deployed_at }` | 公开存活探针，返回当前运行版本的 Git SHA 与部署时间（用于自动部署验收与接口管理页版本校验） |
| `GET /health/ready` | — | `{ status: "ok" \| "degraded", git_sha, deployed_at, checks: { postgres, redis, minio, milvus } }` | 公开全量依赖就绪探针，并发实测四大依赖（均通过返回 200，任一异常返回 503） |

### 2.1 鉴权（`auth`）

| 方法与路径 | 请求参数 / Body | 响应核心字段 | 说明 |
| :--- | :--- | :--- | :--- |
| `GET /api/auth/registration-status` | — | `{ registration_enabled }` | 公开查询当前是否开放新用户注册 |
| `GET /api/auth/check-availability` | Query: `username?`, `email?` | `{ username_available, email_available }` | 注册前实时校验用户名或邮箱是否可用（受 IP 限流保护） |
| `POST /api/auth/send-email-code` | `{ email }` | `{ ok: true, cooldown_seconds }` | 通过发信邮箱池发送 6 位注册邮箱验证码（Redis 存 5 分钟 + 60s 冷却） |
| `POST /api/auth/register` | `{ username, email, email_code, password }` | `{ id, username, email, roles, permissions, created_at }` | 校验邮箱验证码后注册新用户 |
| `POST /api/auth/login` | `{ username, password }` | `{ access_token, token_type: "bearer", user: UserInfo }` | 创建登录会话，签发短期 JWT 和刷新 Cookie |
| `POST /api/auth/refresh` | HttpOnly Cookie `agent_refresh` | 与登录相同 | 轮换刷新凭证并换发 JWT |
| `POST /api/auth/logout` | Cookie `agent_refresh` | `{ ok: true }` | 撤销当前登录会话，清除 Cookie，并通知已开 SSE |
| `GET /api/auth/me` | Header JWT | `{ id, username, email, roles, permissions, created_at }` | 获取当前登录用户及实时 RBAC 角色与权限码 |

访问令牌包含 `sid`。业务接口查验 PostgreSQL 的账号与会话状态，Redis 命中已撤销状态时可提前拒绝。刷新 Cookie 的路径为 `/api/auth`，使用 `HttpOnly`、`SameSite=Strict` 以及部署环境的 `Secure` 设置。Cookie 认证检查浏览器来源。发现已用刷新凭证被重放时撤销该家族，返回 401 `REFRESH_REUSED`。统一请求层合并并行 401 的刷新请求，成功后仅重试原请求一次。会话撤销会关闭已建立的知识库和对话 SSE，通知漏送时由周期性回源兜底。

登录、注册、实时查重、发码和对话执行均接入 Redis 滑动窗口限流。超额返回 429 `RATE_LIMITED`，限流服务暂不可用时返回 503 `RATE_LIMIT_UNAVAILABLE`。访问会话校验可回源 PostgreSQL。

### 2.1.1 系统控制台（`console`，RBAC 保护）

| 方法与路径 | 请求参数 / Body | 响应核心字段 | 说明 |
| :--- | :--- | :--- | :--- |
| `GET /api/console/status` | Header JWT | `{ ok: true }` | 校验 `console:access` 权限（无权限返回 `403 PERMISSION_DENIED`） |
| `GET /api/console/analytics/overview` | Query: `days` (`7\|14\|30`), `force_refresh?` | `AnalyticsOverviewResponse` | 获取数据大屏总览（实时在线/DAU、对话耗时与成功率、RAG 入库流水线、模型模态/供应商分布、活跃用户 Top 5 与逐日序列；需 `console:analytics:read`） |
| `GET /api/console/users` | Header JWT | `ConsoleUserItem[]` | 获取全站用户清单（含可解密账号密码回显；需 `console:users:read`） |
| `POST /api/console/users/update` | `{ user_id, username, email, role_code, status, password? }` | `ConsoleUserItem` | 编辑用户资料、单一角色、状态与重置密码（需 `console:users:write`，改角色另需 `console:users:assign_roles`） |
| `POST /api/console/users/set-status` | `{ user_id, status }` | `ConsoleUserItem` | 启用或禁用账号（需 `console:users:write`；禁止禁用自己；禁用时撤销所有在线会话） |
| `POST /api/console/users/revoke-sessions` | `{ user_id }` | `{ ok: true, revoked_sessions }` | 强制注销指定用户的全部活跃登录会话（需 `console:users:write`） |
| `POST /api/console/users/delete` | `{ user_id }` | `{ ok: true }` | 永久删除指定用户账号（需 `console:users:write`；防自删、防删唯一管理员；应用层事务显式级联清理关联数据） |
| `POST /api/console/users/set-roles` | `{ user_id, role_codes }` | `ConsoleUserItem` | 更新指定用户的单一角色（需 `console:users:assign_roles`；禁止移除自身或最后一名管理员） |
| `GET /api/console/permissions` | Header JWT | `PermissionItem[]` | 获取系统全部权限点清单（按模块分组，走 Redis 缓存；需 `console:roles:read`） |
| `GET /api/console/roles` | Header JWT | `RoleItem[]` | 获取角色列表、绑定权限与关联用户数（走 Redis 缓存；需 `console:roles:read`） |
| `POST /api/console/roles/create` | `{ code, name, description, permissions }` | `RoleItem` | 新建自定义角色并绑定权限（需 `console:roles:write`，支持 `Idempotency-Key`） |
| `POST /api/console/roles/update` | `{ code, name, description, permissions }` | `RoleItem` | 更新角色名称、说明及权限矩阵（需 `console:roles:write`；内置 `admin` 核心权限不可移除） |
| `POST /api/console/roles/delete` | `{ code }` | `{ ok: true }` | 删除自定义角色（需 `console:roles:write`；禁止删除系统内置角色） |
| `GET /api/console/apis` | Header JWT | `ManagedApiItem[]` | 获取受控公开接口开关清单（走 Redis 缓存；需 `console:apis:read`） |
| `POST /api/console/apis/toggle` | `{ key, enabled }` | `ManagedApiItem` | 切换受控接口开放状态（需 `console:apis:write`） |
| `GET /api/console/prompts` | Header JWT | `SystemPromptItem[]` | 获取各模型职责系统提示词与合规规则条款配置（走 Redis 缓存；需 `system:settings:write`） |
| `POST /api/console/prompts/update` | `{ key, content }` | `SystemPromptItem` | 保存自定义系统提示词或合规规则条款（需 `system:settings:write`） |
| `POST /api/console/prompts/reset` | `{ key }` | `SystemPromptItem` | 将指定系统提示词或规则重置为内置默认值（需 `system:settings:write`） |
| `GET /api/console/announcements` | Header JWT | `AnnouncementItem[]` | 获取全部系统公告（含草稿与已发布，走 Redis 缓存；需 `console:announcements:read`） |
| `POST /api/console/announcements/create` | `{ title, content, level, published }` | `AnnouncementItem` | 新建系统公告（需 `console:announcements:write`，支持 `Idempotency-Key`） |
| `POST /api/console/announcements/update` | `{ id, title, content, level, published }` | `AnnouncementItem` | 更新系统公告内容与级别（需 `console:announcements:write`） |
| `POST /api/console/announcements/toggle` | `{ id, published }` | `AnnouncementItem` | 切换系统公告发布/下线状态（需 `console:announcements:write`） |
| `POST /api/console/announcements/delete` | `{ id }` | `{ ok: true }` | 删除系统公告（需 `console:announcements:write`） |
| `GET /api/console/mail-accounts` | Header JWT | `MailAccountItem[]` | 获取发信邮箱池清单（Redis 仅存密文，响应面向管理员解密回显；需 `console:mail:read`） |
| `POST /api/console/mail-accounts/create` | `CreateMailAccountRequest` | `MailAccountItem` | 新增发信邮箱（加密存库；需 `console:mail:write`，支持 `Idempotency-Key`） |
| `POST /api/console/mail-accounts/update` | `UpdateMailAccountRequest` | `MailAccountItem` | 更新发信邮箱配置（需 `console:mail:write`） |
| `POST /api/console/mail-accounts/toggle` | `{ id, enabled }` | `MailAccountItem` | 启用或停用发信邮箱（需 `console:mail:write`） |
| `POST /api/console/mail-accounts/delete` | `{ id }` | `{ ok: true }` | 删除发信邮箱（需 `console:mail:write`） |
| `POST /api/console/mail-accounts/test` | `{ id, to_email }` | `MailAccountItem` | 使用指定发信邮箱发送测试邮件验证连通性（需 `console:mail:write`） |
| `GET /api/announcements/active` | Header JWT（任意登录用户） | `AnnouncementItem[]` | 获取当前已发布的有效系统公告，供工作台顶部轮播横幅与详情弹窗展示 |

注册接口默认仅分配普通用户角色（`user`）；管理员角色（`admin`）仅通过数据库向 `identity.user_roles` 手动写入，权限变更在服务端即时生效（配合 Redis 两层缓存精准失效），不固化在 JWT 中。

### 2.2 会话管理（`chat_thread`）

| 方法与路径 | 请求参数 / Body | 响应核心字段 | 说明 |
| :--- | :--- | :--- | :--- |
| `GET /api/chat-thread/list` | — | `ChatThread[]` | 当前用户会话列表（按更新时间倒序） |
| `POST /api/chat-thread/create` | `{ title? }` | `ChatThread`（含 `thread_id`） | 创建新会话（支持 `Idempotency-Key`） |
| `POST /api/chat-thread/rename` | `{ thread_id, title }` | `ChatThread` | 重命名会话 |
| `POST /api/chat-thread/delete` | `{ thread_id }` | `{ ok: true }` | 删除会话及关联执行尝试 |
| `GET /api/chat-thread/messages` | Query: `thread_id` | `{ thread_id, messages: MessageItem[], pending_interrupt: InterruptPayload \| null }` | 拉取历史消息（含合规告警卡片字段 `compliance_violation`）与挂起的 HITL 中断态 |
| `GET /api/chat-thread/state` | Query: `thread_id` | `{ thread_id, next_nodes: string[], checkpoint_id: string \| null, values: Record<string, any> }` | 获取当前 Graph State 快照 |

### 2.3 对话与 HITL 执行（`chat`）

| 方法与路径 | 请求参数 / Body | 响应类型 | 说明 |
| :--- | :--- | :--- | :--- |
| `POST /api/chat/stream` | `{ thread_id, message, kb_ids?, models? }` | `text/event-stream` | 发送新消息（可选挂载知识库和覆盖模型），流式返回带事件 `id` 的执行事件 |
| `POST /api/chat/resume` | `{ thread_id, interrupt_id, decision }` | `text/event-stream` | 提交 HITL 人工决策恢复统一执行图，继续流式返回 |
| `GET /api/chat/runs/{run_id}/events` | Header `Last-Event-ID` 或 Query `last_event_id` | `text/event-stream` | 从 Redis Streams 缓冲按 `Last-Event-ID` 补拉断线期间遗漏的 SSE 事件（支持弱网续传） |

`decision` 结构约定：
```json
{
  "action": "approve | reject | edit | input",
  "data": {},
  "reason": null
}
```
- `approve`：同意继续执行（如高风险工具调用审批通过）
- `reject`：拒绝执行，可附带 `reason` 说明原因
- `edit`：修订参数或内容后继续，`data` 携带修订后的结构化数据
- `input`：向 Agent 补充额外信息，`data` 携带用户输入内容

### 2.4 知识库与 RAG（`knowledge`）

| 方法与路径 | 请求参数 / Body | 响应核心字段 | 说明 |
| :--- | :--- | :--- | :--- |
| `GET /api/knowledge/list` | — | `KnowledgeBaseItem[]` | 获取当前用户全部知识库及下属文档清单 |
| `GET /api/knowledge/events` | JWT Bearer | `text/event-stream` | 接收当前用户入库进度变化通知（空闲每 25 秒发送 `: keepalive\n\n` 心跳帧防代理断连） |
| `POST /api/knowledge/create` | `{ name, description? }` | `KnowledgeBaseItem` | 创建新知识库（支持 `Idempotency-Key`） |
| `POST /api/knowledge/update` | `{ kb_id, name, description? }` | `KnowledgeBaseItem` | 更新知识库名称与用途说明 |
| `POST /api/knowledge/update-config` | `{ kb_id, config }` | `KnowledgeBaseItem` | 更新分块、查询策略、混合检索和重排配置 |
| `POST /api/knowledge/delete` | `{ kb_id }` | `{ ok: true }` | 删除知识库并清理 Milvus 子向量与 MinIO 对象存储原文/检查点（兼容历史磁盘路径） |
| `POST /api/knowledge/document-upload` | `multipart/form-data`: `kb_id`, `file` | `KnowledgeDocumentItem` | 流式保存原文件至 MinIO，状态为 `uploaded`（HTTP 201） |
| `POST /api/knowledge/document-recommend-chunking` | `{ doc_id }` | `{ chunking: ChunkingConfig, reason: string }` | 基于待入库文件的元数据和结构统计生成建议 |
| `POST /api/knowledge/document-ingest` | `{ doc_id, chunking?: ChunkingConfig }` | `KnowledgeDocumentItem` | 确认入库，提交后台队列（HTTP 202） |
| `POST /api/knowledge/document-retry` | `{ doc_id }` | `KnowledgeDocumentItem` | 使用原文件重试失败任务（HTTP 202） |
| `POST /api/knowledge/document-toggle` | `{ doc_id, enabled }` | `KnowledgeDocumentItem` | 启用或停用指定文档检索（即时生效） |
| `POST /api/knowledge/document-delete` | `{ doc_id }` | `{ ok: true }` | 删除指定文档并清理 Milvus 子块、PG 父块与 MinIO 对象 |
| `POST /api/knowledge/retrieve` | `{ query, kb_ids, top_k? }` | `RetrievedChunkItem[]` | 查询扩展、混合召回与重排预览 |
| `GET /api/knowledge/settings` | — | `{ has_mineru_token, mineru_token, updated_at }` | 获取当前账号的知识库解析设置（向本人回显已保存的 MinerU Token） |
| `POST /api/knowledge/settings` | `{ mineru_token }` | `{ has_mineru_token, mineru_token, updated_at }` | 保存或更新当前账号的个人 MinerU Token；传空字符串清除 |

知识库配置的 `query_strategy` 可选 `single` 或 `multi_query`，默认 `single`。多查询策略保留原始查询，额外生成最多两条改写或子问题，按父块融合召回，使用原查询重排。召回测试和 Agent 共用该策略。指定多个库时以请求顺序中的第一个可访问库作为检索策略，召回范围仍覆盖所有指定库。未指定库的 Agent 检索沿用最近更新的自有库配置。显式传入的 `top_k` 优先于库配置。

上传只保存原文件。策略推荐由 `chunking_advisor` 角色模型根据文件格式、大小、可读取的 PDF 页数或文本结构计数给出。推荐请求只使用元数据与统计值。建议包含 `chunk_strategy`、`child_chunk_size`、`child_chunk_overlap` 和理由。推荐服务不可用时返回 503，文档仍可按默认配置入库。

确认时省略 `chunking` 即使用知识库当前的默认分块设置，传入的策略只应用于该文档。后端保存当次入库配置，向量模型沿用知识库索引。知识库内只有待确认的文档时仍可更改向量模型。富格式文件（PDF / Office / 图片）在确认和重试时严格校验当前账号已在 `knowledge.user_settings` 中配置个人 MinerU Token，服务端不提供公共兜底。长 PDF 仍按页范围分批解析，合并后执行语义分块。

确认和重试返回 `status: "processing"`，表示任务已提交给独立 Worker。Worker 使用 PostgreSQL 通知唤醒和租约回收。在途文档遇到向量代际切换时回到 `queued`，继续复用原解析检查点。文档可带 `ingest_stage`（`queued`、`parsing` 或 `indexing`）与 PDF 页数进度 `pages_done`、`pages_total`。成功后状态为 `ready`，失败后为 `failed` 并附错误原因。重试保留文档 ID、确认入库时的设置和已完成批次。状态为 `uploaded` 的文档可以删除，排队或执行中的文档及其知识库删除请求返回 409。

知识库事件流在订阅建立时发送 `knowledge_ready`，变化时发送 `knowledge_changed`，两者的 `data` 都是 `{}`，并在空闲期间每 25 秒发送 `: keepalive\n\n` SSE 注释心跳帧防止代理超 600 秒强断。收到任一事件后读取 `GET /api/knowledge/list` 获取最新快照。断线重连使用相同流程补齐离线期间的状态变化。通知可合并，知识库事件不携带对话 `run_id`。

### 2.5 模型目录与设置

| 方法与路径 | 响应核心字段 | 说明 |
| :--- | :--- | :--- |
| `GET /api/meta/models` | `{ loaded_models, roles, role_options, model_labels }` | 获取各职责的可用模型与当前职责绑定 |
| `GET /api/models/list` | `{ can_manage, platforms, models, providers, roles }` | 设置页模型、提供商和权限 |
| `POST /api/models/platforms/create` | `{ ok }` | 新增个人平台连接 |
| `POST /api/models/platforms/update` | `{ ok, reindex_documents }` | 更新个人平台，地址或协议变化时安排受影响的向量文档重建 |
| `POST /api/models/platforms/delete` | `{ ok }` | 传 `{ id, model_ids }`，一次删除平台及确认框列出的模型 |
| `POST /api/models/platforms/import-bailian` | `{ ok, added_models }` | 传 `{ id }`，动态同步百炼兼容模型到指定 DashScope 平台（自动过滤三方未开通模型与非兼容模型） |
| `POST /api/models/platforms/import-bailian-speech` | `{ ok, added_models }` | 传 `{ id }`，批量导入百炼语音识别与合成预设模型 |
| `POST /api/models/platforms/quotas` | `{ ok, platform_id, models }` | 传 `{ id }`，查询指定 DashScope 平台（须已保存 API Key）下各模型的实时限流与定价信息 |
| `POST /api/models/create` | `{ ok }` | 新增模型并关联平台，后端生成内部 ID |
| `POST /api/models/update` | `{ ok, reindex_documents }` | 修改所属平台、模态和生成参数。向量空间变化时返回已排队文档数 |
| `POST /api/models/delete` | `{ ok }` | 传 `{ id }` 删除未被引用的模型 |
| `POST /api/models/clear-local-voice-profiles` | `{ ok: true, removed_voice_profiles }` | 传 `{ id }`，清理本人指定 TTS 模型的本地音色引用 |
| `POST /api/models/set-role` | `{ ok }` | 传 `{ role, model_id }` 统一修改职责绑定（控制台与对话选择器共用） |

目录读写以登录账号为范围，默认职责由各账号自行绑定。平台新建和编辑接收 `name`、`provider`、`base_url` 和 `api_key`。模型编辑使用稳定的内部 `id`，同一账号在同一平台下的上游名称唯一。新账号的个人平台、模型和默认职责绑定均为空。提供商选项与职责定义供用户手动配置。

`base_url` 为 `null` 时使用部署配置或提供商默认地址。DashScope（阿里云百炼）平台支持自动归一化用户粘贴的 `API Host`、裸域名或 `/api/v1` 地址为 `/compatible-mode/v1`。要求认证的提供商在保存平台时必须填写 API Key。提供商元数据通过 `requires_api_key` 声明该要求。常规账号可使用默认地址及官方 HTTPS 端点，管理员可为自己的平台配置自定义网关。更换地址或提供商时需要明确替换或清除旧密钥。平台响应返回所有者配置的 Base URL、`has_api_key` 及面向账号本人解密回显的 `api_key`。

批量导入按平台和上游名称去重，保留已有模型的 ID、类型和配置；新条目默认启用且 `display_name` 默认与 `upstream_name` 一致。导入只写入本地模型目录，各账号的实际额度以百炼控制台为准。Sambert 需使用北京地域的百炼连接。

删除平台时，`model_ids` 必须与平台当前关联的模型 ID 集合一致，省略时按空集合处理。列表有变化时返回 `409 MODEL_PLATFORM_MODELS_CHANGED`，客户端重新读取目录供用户确认。存在默认职责、知识库、入库记录或私有音色引用时返回 `409 MODEL_IN_USE`。删除在一个事务中提交，任何关联模型无法删除时整次操作失败。

修改向量服务、模型名称或维度时建立新的索引代际。已就绪文档会用保留的父块重新生成子块和向量。已经被职责或索引引用的模型改类型、停用或删除之前，须解除相应引用。

职责或索引引用导致的 `409 MODEL_IN_USE` 在 `detail` 返回 `{ dependency: "catalog_references", roles, knowledge_bases, ingestion_jobs }`。职责和知识库用名称表示。每条入库记录包含 `file_name`、`knowledge_base` 和 `status`，包含仍引用该模型的历史记录。知识库和文档只向其所有者展示名称，账号外的条目不进入引用结果。

存在私有音色时，修改其 TTS 模型的上游名称、类型、所属平台，修改平台服务地址或提供商，或者删除模型，返回 `409 MODEL_IN_USE`，`detail` 给出 `{ dependency: "voice_profiles", model_ids }`。用户可删除自己的音色。百炼端无法清理时，用户可显式清理自己的 TTS 模型本地音色引用，以恢复目录管理。清理影响该账号在此模型下保存的音色选择，百炼端的音色需另行核对与清理。

`ModelRoleOptions` 包含 `role`、`label`、`kind`（`chat` / `embedding` / `rerank`）、`group`（`graph` / `knowledge`）、`default_model` 和 `models`（模型 ID 数组）。设置页的默认职责也返回 `group`。未绑定的职责使用空字符串。知识库未设置重排时使用空的 `rerank_model`。

`POST /api/chat/stream` 可传 `models`，以职责为键、模型 ID 为值。对话流程支持 `router`（意图）、`chitchat`（闲聊）、`normal`（正常）、`reviewer`（审核）。知识库检索另支持 `query_expansion`、`embedding`、`rerank`。省略的职责沿用服务端或知识库默认值。无效职责或模型返回 422。显式选择向量模型时，所有挂载的知识库须使用该模型，否则返回 409。未挂载时，显式选择将检索范围限制为该模型的知识库。HITL 恢复沿用原轮次的选择。


### 2.6 语音对话（`voice`）

| 方法与路径 | 请求参数 / Body | 响应 | 说明 |
| :--- | :--- | :--- | :--- |
| `GET /api/voice/config` | — | `{ asr_models, tts_models, voices, system_voices }` | 获取启用的语音模型、私有音色和系统音色 |
| `POST /api/voice/transcribe` | `multipart/form-data` 的 `model_id`、`audio` | `{ text }` | 识别一轮语音，空文本表示没有识别结果 |
| `POST /api/voice/enroll` | `multipart/form-data` 的 `model_id`、`name`、`audio` | `VoiceProfile` | 将本人样本提交百炼创建私有音色 |
| `POST /api/voice/import-onnx` | `multipart/form-data` 的 `name`、`archive` | `VoiceProfile` | 导入自有音色模型包（自动识别 Piper ONNX / GPT-SoVITS 并流式上传至 MinIO） |
| `GET /api/voice/download/{voice_id}` | 路径参数 `voice_id` | 二进制文件流（`FileResponse`） | 导出下载当前用户拥有的自有音色模型包 |
| `POST /api/voice/delete` | `{ voice_id, local_only? }` | `{ ok: true, remote_deleted }` | 删除当前用户的音色。默认先在百炼或 MinIO 删除 |
| `POST /api/voice/preview` | `{ voice_id }` 或 `{ system_model_id }` | 流式 `audio/mpeg` / `audio/wav` | 使用就绪音色播报试听文案 |
| `POST /api/voice/synthesize` | `{ thread_id, message_id, voice_id }` 或 `{ thread_id, message_id, system_model_id }` | 流式 `audio/mpeg` / `audio/wav` | 朗读用户会话中已完成轮次的最终助手回复 |
| `POST /api/voice/chat/stream` | `multipart/form-data`（`thread_id`、`audio`、`voice_id`/`system_model_id`、`kb_ids`、`models` 等） | `text/event-stream` | 单连接流式语音对话（服务端转写 + 主图生成 + 句级分段合成与直推音频帧，受 `guarded_stream` 保护） |

模型列表项为 `{ id, label }`。`tts_models` 列出可用于音色复刻的模型，`system_voices` 列出以模型 ID 选择的 Sambert 系统音色，试听文案按音色支持的语种选择。模型目录接受百炼的 `asr` 与 `tts` 类型，语音模型共享所属平台的地址和凭证。语音设置、模型选择和音色均独立于对话职责。

`VoiceProfile` 为 `{ id, model_id, name, status }`，状态为 `pending`、`ready` 或 `failed`。音色和会话均按 JWT 用户校验归属，未就绪的音色返回 409。转写与录入均接收 16 kHz 单声道 16 位 PCM WAV。转写最多 45 秒，音色录入 10 至 60 秒。应用持久化私有音色的标识和状态，录入样本、输入录音和合成音频均随请求处理。

音色默认删除时，百炼确认删除或确认音色已不存在后返回 `remote_deleted: true`。百炼端无法确认时返回 `502 VOICE_REMOTE_DELETE_FAILED`，保留本地记录以便重试。显式传 `local_only: true` 可独立移除本地记录，返回 `remote_deleted: false`，音色可能仍留在百炼。

没有可朗读的正文时返回 `422 VOICE_REPLY_EMPTY`。超出合成长度的回复朗读前段，并提示剩余内容见文字回复。预取首帧期间发现会话已撤销时返回 `401 SESSION_REVOKED`。流中途撤销时停止输出音频。

#### 百炼语音预设

附带的额度导出包含 72 个语音条目。模型控制台的「平台 → 导入百炼模型」提供其中 56 项，涵盖 9 个语音识别模型、4 个可复刻音色的合成模型和 43 个 Sambert 系统音色。转写统一接收 16 kHz WAV，8 kHz 模型的采样率由服务端转换。使用 Sambert 播报时，回复语言须与所选音色匹配。

| 暂缓或单独处理的条目 | 原因 |
| :--- | :--- |
| `fun-asr`、`paraformer-v2`、`paraformer-8k-v2`、`qwen-audio-3.1-asr-flash-filetrans`、`qwen3-asr-flash-filetrans`、`qwen-audio-3.1-captioner` | 需要文件任务生命周期和结果读取，音频标注也有独立的返回结构 |
| `qwen3-asr-flash-realtime`、`qwen3-tts-flash`、`qwen3-tts-flash-realtime`、`qwen-audio-3.1-tts-next` | 需要单独适配会话事件、音频输出格式或生成参数 |
| `qwen-audio-3.1-live`、`qwen-audio-3.1-realtime-flash`、`qwen-audio-3.1-realtime-plus`、`qwen3-livetranslate-flash`、`qwen3.8-livetranslate-flash-realtime` | 需要实时对话或翻译流程 |
| `qwen-voice-enrollment` | 属于音色注册服务。本次支持复刻的 Qwen-Audio-TTS 和 CosyVoice 模型走百炼的 `voice-enrollment` 接口 |

协议参考 [百炼语音识别](https://help.aliyun.com/en/model-studio/real-time-speech-recognition-user-guide)、[短音频同步转写](https://help.aliyun.com/en/model-studio/non-realtime-speech-recognition-user-guide)、[Sambert WebSocket](https://help.aliyun.com/zh/model-studio/sambert-websocket-api)及[音色复刻](https://help.aliyun.com/en/model-studio/voice-clone-design-http-api)。

---

## 3. 统一错误规范

所有非 2xx 业务错误统一返回如下 JSON 结构：
```json
{
  "code": "ERROR_CODE",
  "message": "面向用户的错误说明",
  "detail": null
}
```

常用状态码约定：
- `401 Unauthorized`：未携带 Token 或 Token 过期/无效（前端统一清理登录态并跳转登录）。
- `403 Forbidden`：无权限访问目标资源。
- `404 Not Found`：资源（如 `thread_id`）不存在。
- `409 Conflict`：状态冲突（例如同一 `thread_id` 正在执行中、处于 HITL 挂起态却直接调用 `/api/chat/stream`、或重复提交已消费的 `interrupt_id`）。
- `422 Unprocessable Entity`：请求参数校验失败。

---

## 4. 统一 SSE 事件协议

后端使用 FastAPI 原生 `EventSourceResponse` + `ServerSentEvent`，所有事件格式严格为：
```text
id: <stream_event_id>
event: <event_type>
data: <json_string>

```

**对话事件约束**：每条事件的 JSON `data` 均包含 `run_id`（单次执行唯一 ID，前端用于关联流式块与防止会话切换串台），事件同时写入 Redis Streams 缓冲供断线续传。

当前每次发送或恢复各自分配 `run_id`。服务端在 `conversation.run_attempts` 记录尝试、图版本和终态，会话历史继续从既有 Checkpoint 读取。

| `event` | JSON `data` 结构 | 前端处理行为 |
| :--- | :--- | :--- |
| `run_start` | `{ run_id, thread_id }` | 初始化本轮运行态，锁定重复发送 |
| `thread_title` | `{ run_id, thread_id, title }` | 意图节点在默认标题的会话中生成并写入标题后，立即刷新会话列表 |
| `node_start` | `{ run_id, node, task_id? }` | 高亮当前正在执行的 Graph 节点 |
| `node_end` | `{ run_id, node, task_id? }` | 标记节点完成 |
| `token` | `{ run_id, message_id, content, reasoning?, provisional? }` | 模型实时流式增量分片（当前默认 `provisional: false`，直接逐 Token 写入助手消息气泡） |
| `answer` | `{ run_id, message_id, content }` | 模型步骤完成且无工具调用时发布完整正文，并收起本轮执行过程 |
| `progress` | `{ run_id, message_id, progress_id, text }` | 追加模型主动发布的进度说明，运行结束后折叠到本轮执行过程 |
| `message_remove` | `{ run_id, message_id }` | 撤回指定消息气泡（保留协议兼容） |
| `compliance_violation` | `{ run_id, message_id, blocked_message_id, violated_rules, reason, notice }` | 并行旁路合规审核命中违规：立即隐藏已流式输出的正文并替换为规则告警卡片（仅展示 `notice` 与 `violated_rules`，不向终端用户暴露内部 `reason`） |
| `tool_call` | `{ run_id, message_id?, tool_call_id, name, args }` | 记录工具调用事件（状态：`running`） |
| `tool_result` | `{ run_id, tool_call_id, name, output, is_error, sources? }` | 更新对应工具卡片为 `success` / `error` |
| `interrupt` | `{ run_id, interrupt_id, kind, title, description?, payload }` | 挂起执行并按 `kind` 查前端注册表渲染 HITL 交互卡片 |
| `state_update` | `{ run_id, next_nodes, values }` | 更新右侧调试抽屉中的 Graph State |
| `error` | `{ run_id, code, message }` | 展示流内错误提示 |
| `done` | `{ run_id, status, duration_ms?, final_message_id? }` | 结束本次流；`status` 取值：`completed` \| `interrupted` \| `cancelled` \| `error` |

---

节点起止来自 LangGraph 的 `tasks` 模式。当前主图节点为 `route_node`、`chitchat` 与 `normal`（`orchestrator-4`），合规审核由流式适配器旁路并行执行，不再作为串行图节点阻塞首字输出。标题由意图节点的 `updates` 先行发布，用户手动标题优先。同名节点可通过 `task_id` 区分。工具调用、结果与正文补发来自 `updates`，模型正文增量来自 `messages`。
对话历史通过消息和 Checkpoint 恢复工具调用、返回结果、合规告警卡片（`MessageItem.compliance_violation`）与挂起的 HITL 卡片。节点起止用于当前流式状态和调试抽屉。
模型可调用 `report_progress` 发布简短的用户可读说明。后端从 `updates` 提取该调用并发出 `progress`。历史消息的 `progress` 数组包含 `{ progress_id, text }`，供刷新后回看。进度文案与正文 token 分开归约。
完成后的 `duration_ms` 为本轮从发送到完成的耗时，含人工等待时间。同一值保存在历史用户消息中。路由与审核模型的输出不会进入正文事件。

`final_message_id` 仅在本轮完成、合规审核通过（`review_passed=True`）且检查点中的最终助手回复含正文时下发。语音模式以这个字段触发朗读，包括最终完成的 HITL 恢复；触发 `compliance_violation` 拦截时不返回 `final_message_id`。

知识库工具的 `sources` 是本次检索命中的来源快照数组。每项包含 `parent_id`、`kb_id`、`doc_id`、`file_name`、`section_path` 和 `content`。回答通过 `[来源](#source-<parent_id>)` 引用本轮来源，前端显示紧凑的编号并提供就近的来源预览。历史消息的 `tool_calls[].sources` 提供相同快照。
明确要求运行 RAG 或检索知识库时，本轮至少尝试一次检索。传入 `kb_ids` 时检索限定在这些库。为空时检索当前用户拥有的可用知识库。引用取自实际召回结果。

## 5. HITL 全链路闭环约定

1. **触发中断**：
   - Agent 节点内部调用 LangGraph `interrupt({...})`。
   - PostgreSQL `AsyncPostgresSaver` 持久化当前 Checkpoint 与 Interrupt 载荷。
   - 后端事件翻译器发出 `event: interrupt`，随后发出 `event: done`（`status: "interrupted"`）。
2. **挂起态保护**：
   - 会话存在未决 `interrupt` 时，若前端误调 `POST /api/chat/stream`，后端必须拒绝并返回 `409 Conflict`。
3. **页面刷新可恢复**：
   - 用户刷新页面或切换回该会话时，前端调用 `GET /api/chat-thread/messages?thread_id=...`。
   - 后端合并返回历史消息与 Checkpointer 中未决的 `pending_interrupt`，前端据此立即恢复 HITL 卡片。
4. **人工决策恢复**：
   - 用户在卡片中操作后，前端调用 `POST /api/chat/resume` 传入 `thread_id`、`interrupt_id` 与 `decision`。
   - 后端校验 `interrupt_id` 有效后，按中断 ID 构造 `Command(resume={interrupt_id: decision})` 恢复同一 `thread_id` 的图执行，并继续以标准 SSE 流向前端推送后续事件（支持多轮连续中断）。
   - 恢复沿用原轮次的知识库范围、单轮模型覆盖及已记录的对话职责默认模型 ID。默认绑定的修改应用于新轮次。
   - 恢复需要原轮次的回复模型仍可用。如果该模型已停用或删除，恢复会报模型不可用。修改默认绑定只影响新轮次。
