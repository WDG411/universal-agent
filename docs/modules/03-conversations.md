# 03 - 会话管理模块设计文档

> **版本**：v2.0（Rust/React 重构设计基线）  
> **更新日期**：2026-12-13  
> **对照基线**：历史提交 `f5a4fd9`、数据库冻结基线 `deploy/migrations/001_schema.sql`、当前 `crates/gateway-server` 与 `frontend/src/features/chat/`

---

## 1. 模块定位与边界

### 1.1 核心职责
会话管理模块（`conversations`）是控制面网关 `crates/gateway-server` 中负责**会话元数据、明文历史投影、关联工具/审批记录与合规状态**的核心领域模块：
1. **会话生命周期管理**：面向当前登录用户提供会话创建、置顶/取消置顶、用户重命名、首轮 AI 自动命名（原子条件保护）、列表查询（置顶优先 + 活跃时间倒序）与级联删除。
2. **所有权与多租户隔离**：所有会话读写均在数据访问层以 `(thread_id, user_id)` 联合校验归属权（管理员仅在明确授权的审计/合规接口中越权访问），防止越权读取或跨租户操作。
3. **明文历史与结构化读模型**：彻底废除 `f5a4fd9` 的 LangGraph `checkpoint.*` 二进制检查点表，直接基于 PostgreSQL 明文表 `conversation.threads`、`conversation.messages`、`conversation.tool_calls`、`conversation.hitl_requests` 提供支持游标分页的历史查询与未决 HITL 状态聚合。
4. **无锁原子合规状态更新**：替代旧版 `RunGate` 检查点写锁，采用单行条件 CAS SQL（`WHERE compliance_status = $expected`）原子更新消息/HITL 合规状态，并在违规时向统一 Redis Streams 推送 `compliance_replaced` / `compliance_violation` 事件。
5. **双端协议收敛**：统一承接 Web 端 RESTful 风格 `/api/conversations/*` 与 Android 端 RPC 风格 `/api/chat-thread/*` 接口，底层共享同一套 `ConversationService` 与 DTO 映射。

### 1.2 明确不做什么（边界红线）
- **不执行 LLM 推理、多角色路由或工具循环**：对话流式执行、工具调用循环与 HITL 恢复编排归属「04 - Agent 运行编排与长期记忆模块」。
- **不维护任何 LangGraph Checkpoint 表**：严禁创建或读写 `checkpoint.checkpoints` / `checkpoint_blobs` / `checkpoint_writes`；历史恢复完全依赖明文关系表。
- **不负责模型目录与凭据加解密**：不解析模型 API Key，不维护 `model_catalog.*` 表；仅在 `conversation.messages.model_id` 中记录逻辑外键 ID。
- **不承载长期记忆抽取与向量召回**：长期记忆归属 `memory.*` 与 `ai-runtime`，会话删除时仅通过 `infra.outbox_events` 发出清理事件，不直接操作 Milvus。
- **不在无模型或存储失败时伪造本地会话/假数据**：严禁前端或后端在持久化失败时静默降级为内存假会话或返回硬编码假成功。

### 1.3 对外提供的 Rust Trait / Service 接口

目标抽象位于 `crates/gateway-server/src/conversations/`：

```rust
/// 分页查询参数（基于单调递增 seq 的向前/向后游标分页）
pub struct MessagePageQuery {
    pub before_seq: Option<i64>, // 向前翻页：返回 seq < before_seq 的最新 limit 条
    pub after_seq: Option<i64>,  // 向后增量拉取：返回 seq > after_seq 的 limit 条
    pub limit: u32,              // 默认 50，上限 200
}

pub struct MessagePage {
    pub items: Vec<MessageRecord>,
    pub has_more: bool,
    pub next_before_seq: Option<i64>,
}

/// 标题来源枚举，严格对齐 DB CHECK ('default', 'auto', 'user')
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleSource {
    Default,
    Auto,
    User,
}

/// 合规状态枚举，严格对齐 DB CHECK ('pending', 'passed', 'flagged', 'blocked')
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComplianceStatus {
    Pending,
    Passed,
    Flagged,
    Blocked,
}

/// 会话与明文历史仓储 Trait（PostgreSQL 生产实现 + InMemory 测试实现）
pub trait ConversationStore: Send + Sync {
    // 会话元数据
    fn create_thread(&self, user_id: i64, title: &str, title_source: TitleSource) -> Result<ThreadRecord, ConversationError>;
    fn get_owned_thread(&self, user_id: i64, thread_id: &str) -> Result<Option<ThreadRecord>, ConversationError>;
    fn get_thread_by_id(&self, thread_id: &str) -> Result<Option<ThreadRecord>, ConversationError>;
    fn list_threads_by_user(&self, user_id: i64, limit: u32, offset: u32) -> Result<Vec<ThreadRecord>, ConversationError>;
    fn rename_thread(&self, user_id: i64, thread_id: &str, title: &str) -> Result<ThreadRecord, ConversationError>;
    /// 仅当 title_source = 'default' 时原子更新为 'auto'，返回是否生效
    fn apply_auto_title(&self, user_id: i64, thread_id: &str, title: &str) -> Result<bool, ConversationError>;
    /// 仅修改 pinned_at，严禁改动 updated_at
    fn set_pinned(&self, user_id: i64, thread_id: &str, pinned: bool) -> Result<ThreadRecord, ConversationError>;
    /// 刷新活跃时间（发消息/完成回复时调用）
    fn touch_thread(&self, user_id: i64, thread_id: &str) -> Result<(), ConversationError>;
    /// 单事务级联删除 threads + run_attempts + messages + tool_calls + hitl_requests，并写入 outbox_events
    fn delete_thread_cascade(&self, user_id: i64, thread_id: &str, is_admin: bool) -> Result<bool, ConversationError>;

    // 明文消息（含 seq 分配与分页）
    fn append_message(&self, input: NewMessageInput) -> Result<MessageRecord, ConversationError>;
    fn list_messages_page(&self, thread_id: &str, page: &MessagePageQuery) -> Result<MessagePage, ConversationError>;
    fn get_recent_context_messages(&self, thread_id: &str, limit: u32) -> Result<Vec<MessageRecord>, ConversationError>;

    // 无锁原子合规替换（作用于 conversation.messages / conversation.hitl_requests）
    fn atomic_update_message_compliance(
        &self,
        message_id: &str,
        expected: Option<ComplianceStatus>,
        new_status: ComplianceStatus,
        reason: Option<&str>,
        replacement_content: Option<&str>,
    ) -> Result<MessageRecord, ConversationError>;

    // 工具调用与 HITL 读模型（写入由 04 模块通过本 Trait 完成，保证同一数据源）
    fn list_tool_calls_by_message_ids(&self, thread_id: &str, message_ids: &[String]) -> Result<Vec<ToolCallRecord>, ConversationError>;
    fn list_pending_hitl(&self, thread_id: &str) -> Result<Vec<HitlRecord>, ConversationError>;
}
```

### 1.4 跨模块依赖关系
- **上游调用方**：
  - `http` 路由层（Web `/api/conversations/*` 与 Android `/api/chat-thread/*`）。
  - `04 - runs-and-memory` 模块：在发起/恢复运行前校验 `get_owned_thread`，执行中落盘明文消息与触发 `apply_auto_title` / `touch_thread`。
  - `q.chat.compliance` 后台 Worker：违规时调用 `atomic_update_message_compliance` 并发布合规替换事件。
- **下游依赖**：
  - `auth` 模块：提供 `AuthPrincipal { user_id, role, session_id }` 鉴权主体。
  - `pg` 模块：执行参数化 PostgreSQL 事务（含 `infra.outbox_events` 同事务写入）。
  - `streams` 模块（`EventStreamHub`）：合规替换或自动标题完成后，向 `stream:chat:{thread_id}` 与 `stream:user:{user_id}:events` 发布 SSE 事件。

---

## 2. 历史实现继承与现状缺口对照

下表逐项核对 `f5a4fd9` 源码、当前 `crates/gateway-server/src/{conversations,http,pg_stores}.rs` 及 `frontend/src/features/chat/` 的实现现状与待补齐缺口：

| 能力维度 | `f5a4fd9` 历史实现 | 当前 Rust/React 现状 | 现状缺口与改造要求 |
| :--- | :--- | :--- | :--- |
| **置顶排序与 `updated_at` 保护** | `ChatThreadRepository.set_pinned` 仅更新 `pinned_at`，明确不改 `updated_at`，取消置顶后自然回归原活跃时间位置；`list_by_user` 按 `pinned_at DESC NULLS LAST, updated_at DESC` 排序。 | `001_schema.sql` 触发器 `trg_threads_touch_updated_at` 仅监听 `title`/`title_source`；但 `pg_stores.rs:893` 的 `set_pinned` 显式执行了 `SET pinned_at = ..., updated_at = now()`，`conversations.rs:355` 同样覆盖了 `updated_at`。 | **缺口**：置顶/取消置顶错误篡改了 `updated_at`。<br>**改造**：移除 `set_pinned` 对 `updated_at` 的写入，保持与触发器及历史行为一致。 |
| **标题来源与首轮自动命名** | `CreateThreadRequest` 未传 `title` 时写入 `"新会话"` + `title_source='default'`；显式传 `title` 时写 `'user'`。首轮 `IntentRouter` 生成标题后调用 `apply_auto_title`（`WHERE title_source = 'default'` 原子更新为 `'auto'`）并推送 `thread_title` 事件。 | `pg_stores.rs:826` 创建时硬编码 `title_source = 'user'`；`http.rs:724` 默认标题写成 `"新对话"`；全链路无 `apply_auto_title` 与 `thread_title` 事件。 | **缺口**：自动命名机制完全缺失，且默认标题无法被首轮自动覆盖。<br>**改造**：未传 `title` 时落盘 `'新会话'` + `title_source='default'`；补齐 `apply_auto_title` 原子条件更新。 |
| **用户重命名接口与 UI** | 后端提供 `POST /api/chat-thread/rename`；前端 `ThreadSidebar` 支持行内重命名。 | `ConversationService::rename_conversation` 已写好但未挂路由；`PATCH /api/conversations/{id}` 仅处理 `pinned`；Android `POST /api/chat-thread/rename` 缺失；`ConversationSidebar.tsx` 无重命名按钮。 | **缺口**：前后端均无法重命名会话。<br>**改造**：`PATCH /api/conversations/{id}` 同时支持 `title` 与 `pinned`；补齐 Android `POST /api/chat-thread/rename` 与前端重命名交互。 |
| **明文消息落库与 ID 一致性** | 历史依赖 LangGraph `checkpoint.*` 读取消息，无独立明文消息表。 | `pg_stores.rs:927-945` 写入 `conversation.messages`，但忽略 `run_id`、`reasoning_content`、`model_id`、`metadata`、`compliance_status`；`conversations.rs:639` 返回内存递增 `msg_000001`，与 PG `gen_random_uuid()` 产生的真实 UUID 不一致，且 `self.pg.execute` 用 `let _ =` 静默吞错。 | **缺口**：消息元数据丢失、返回假 ID、SQL 报错被吞。<br>**改造**：`INSERT ... RETURNING id::text, seq, ...` 返回真实 PG UUID 与 `seq`，错误向上透传，绝不吞错。 |
| **明文消息分页与富媒体投影** | `GET /api/chat-thread/messages` 返回 `ThreadMessagesResponse { thread_id, messages, pending_interrupt }`，每条消息聚合 `reasoning`、`tool_calls`（含 `sources`）、`compliance_violation`、`duration_ms`。 | `http.rs:814-847` 全量查表无分页，仅返回 `{id, conversation_id, role, content, created_at}`；`PgConversationStore` 的 `list_tool_calls` / `list_hitl` 均返回空 `Vec::new()`。 | **缺口**：无游标分页；刷新页面后丢失思维链、工具调用记录、引用来源、合规替换卡片与未决 HITL 卡片。<br>**改造**：实现基于 `seq` 的游标分页，聚合 `tool_calls`、`metadata.citations`、`compliance_status` 与 `pending_interrupt`。 |
| **合规状态原子替换** | `PostReplyComplianceCoordinator` 违规时需争抢 `RunGate` 分布式写锁再回写 LangGraph Checkpoint。 | `conversations.rs` 实现了内存 `AtomicComplianceSlot`，但 `ComplianceStatus::Clean`（`"clean"`）与 `001_schema.sql` 的 `'passed'` 冲突；`PgConversationStore::atomic_update_compliance_status` 未写任何 SQL（纯内存假修改）。 | **缺口**：枚举与 DB CHECK 约束不匹配；PG 层完全未落库。<br>**改造**：统一枚举为 `pending/passed/flagged/blocked`；对 `conversation.messages` 执行无锁单行 CAS `UPDATE`，违规时同步更新 `content`/`compliance_reason`/`compliance_checked_at` 并推送 Redis Streams。 |
| **会话级联删除与清理** | `delete_thread_with_checkpoints` 同事务删 `run_attempts` + `threads`，再删检查点并由孤儿巡检兜底。 | `pg_stores.rs:901-909` 仅删 `messages` 和 `threads`，遗漏 `run_attempts`、`tool_calls`、`hitl_requests`，且未写 `infra.outbox_events` 通知清理长期记忆和 Redis Streams。 | **缺口**：逻辑外键残留孤儿记录。<br>**改造**：单事务显式删除 `conversation.{hitl_requests,tool_calls,messages,run_attempts,threads}`，同事务写入 `infra.outbox_events`（routing key `resource.cleanup`）异步清理关联 `memory.entries` 与 Redis Stream。 |
| **Web & Android 路由与幂等统一** | 历史统一 `/api/chat-thread/*`，创建会话支持 `Idempotency-Key` 防抖；DTO 使用 `thread_id`、`is_pinned`。 | `http.rs` 同时挂了 `/api/conversations/*` 与 `/api/chat-thread/*`，但创建无幂等键、列表结构不对称、Android 缺 `/rename` 且 `/messages` 返回裸数组而非对象。 | **缺口**：双端契约不完整、无创建幂等保护。<br>**改造**：明确 Web 与 Android 统一契约映射（见第 4 节），支持 `Idempotency-Key`（Redis 短时幂等缓存）。 |
| **前端降级与状态一致性** | `f5a4fd9` 删除采用乐观更新+失败回滚；不伪造本地会话 ID。 | `ChatWorkspace.tsx:97-112` 在 `createConversation` 失败时静默伪造 `local-${Date.now()}` 会话；`handleTogglePin` 失败未回滚乐观状态；未监听独立合规事件流。 | **缺口**：伪造本地会话导致后续发消息 404，违反零假状态原则。<br>**改造**：删除 `local-*` 伪造降级逻辑，创建失败显式 toast 报错；补齐置顶/重命名/删除失败回滚与合规事件订阅。 |

---

## 3. 数据模型与存储映射

### 3.1 PostgreSQL 表结构与约束（严格对齐 `deploy/migrations/001_schema.sql`）

本模块直接读写 `conversation` Schema 下 4 张核心表（全库采用逻辑外键，零物理 `FOREIGN KEY`，级联清理在应用层单事务内显式维护），并在删除会话时协同写入 `infra.outbox_events`：

#### (1) `conversation.threads`（会话元数据表）
| 字段 | 类型与约束 | 说明 |
| :--- | :--- | :--- |
| `id` | `uuid PRIMARY KEY DEFAULT gen_random_uuid()` | 会话全局唯一标识 |
| `user_id` | `bigint NOT NULL` | 逻辑外键 → `identity.users.id` |
| `title` | `varchar(200) NOT NULL DEFAULT '新会话'`，`CHECK (length(btrim(title)) > 0)` | 侧边栏展示标题，禁止空白 |
| `title_source` | `varchar(20) NOT NULL DEFAULT 'default'`，`CHECK (IN ('default','auto','user'))` | 标题来源状态机，保护用户重命名不被自动标题覆盖 |
| `pinned_at` | `timestamptz NULL` | `NULL` 为未置顶；非空按置顶时间倒序排在顶部 |
| `created_at` | `timestamptz NOT NULL DEFAULT now()` | 创建时间 |
| `updated_at` | `timestamptz NOT NULL DEFAULT now()` | 最后活跃时间；触发器 `trg_threads_touch_updated_at` 仅在 `title`/`title_source` 变更时自动更新，**置顶操作不得修改此列** |

- **索引**：`ix_threads_owner_pin_activity (user_id, pinned_at DESC NULLS LAST, updated_at DESC)`，直接覆盖侧边栏排序查询。

#### (2) `conversation.messages`（明文对话消息表）
| 字段 | 类型与约束 | 说明 |
| :--- | :--- | :--- |
| `id` | `uuid PRIMARY KEY DEFAULT gen_random_uuid()` | 消息主键 |
| `thread_id` | `uuid NOT NULL` | 逻辑外键 → `conversation.threads.id` |
| `run_id` | `uuid NULL` | 逻辑外键 → `conversation.run_attempts.id` |
| `user_id` | `bigint NOT NULL` | 逻辑外键 → `identity.users.id` |
| `seq` | `bigint NOT NULL DEFAULT 0 CHECK (seq >= 0)` | 会话内严格递增序号，用于稳定排序与游标分页 |
| `role` | `varchar(20) NOT NULL CHECK (IN ('system','user','assistant','tool'))` | 消息角色 |
| `content` | `text NOT NULL DEFAULT ''` | 明文正文（合规拦截时原子替换为拦截文案或保留原标记，由 `metadata.original_redacted` 审计） |
| `reasoning_content` | `text NULL` | 推理模型思维链明文 |
| `model_id` | `text NULL` | 逻辑外键 → `model_catalog.models.id` |
| `metadata` | `jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(metadata) = 'object')` | 结构化扩展：`citations`（引用快照数组）、`duration_ms`、`usage`、`response_branch`、`violated_rules`、`replacement_notice` |
| `compliance_status` | `varchar(20) NOT NULL DEFAULT 'pending' CHECK (IN ('pending','passed','flagged','blocked'))` | 合规状态（与 `ComplianceStatus` 枚举 1:1 对齐） |
| `compliance_reason` | `varchar(500) NULL` | 违规原因摘要 |
| `compliance_checked_at` | `timestamptz NULL` | 合规审核完成时间 |
| `created_at` / `updated_at` | `timestamptz NOT NULL DEFAULT now()` | 触发器 `trg_messages_touch_updated_at` 自动维护 `updated_at` |

- **索引**：
  - `ix_messages_thread_seq (thread_id, seq ASC, created_at ASC)`（历史分页主索引）
  - `ix_messages_run (run_id)`
  - `ix_messages_compliance_pending (compliance_status, created_at) WHERE compliance_status IN ('pending', 'flagged')`

#### (3) `conversation.tool_calls` 与 `conversation.hitl_requests`（关联读模型）
- `conversation.tool_calls`：关键字段 `id`, `thread_id`, `run_id`, `message_id`, `call_id`, `tool_name`, `arguments (jsonb)`, `result (jsonb)`, `status ('pending'|'running'|'succeeded'|'failed'|'cancelled')`, `error_message`, `started_at`, `finished_at`；索引 `ix_tool_calls_thread_created`、`ix_tool_calls_message`。
- `conversation.hitl_requests`：关键字段 `id`, `thread_id`, `run_id`, `message_id`, `user_id`, `action_type`, `payload (jsonb)`, `status ('pending'|'approved'|'rejected'|'expired')`, `compliance_status`, `compliance_reason`, `decision_by`, `decision_note`, `decided_at`；索引 `ix_hitl_thread_created`、`ix_hitl_user_pending`。

#### (4) `infra.outbox_events`（删除级联清理发件箱）
- 删除会话时在同一个 PG 事务内插入 `event_key = 'thread:delete:{thread_id}'`、`routing_key = 'q.resource.cleanup'`、`payload = {"resource_type":"thread","thread_id":"...","user_id":123}`，确保异步清理关联 `memory.entries`（逻辑软删/删 Milvus 向量）与 Redis Stream Key。

### 3.2 Redis Streams 与缓存 Key 设计

| Key 模式 | 数据结构 | TTL / 上限 | 用途 |
| :--- | :--- | :--- | :--- |
| `stream:chat:{thread_id}` | Redis Stream | `MAXLEN ~ 2000`, `EX 600s` | 会话级实时事件流（含 `thread_title`、`compliance_replaced` 及 04 模块对话流事件），支持 `Last-Event-ID` 断线续传 |
| `stream:user:{user_id}:events` | Redis Stream | `MAXLEN ~ 500`, `EX 3600s` | 用户级异步事件总线（跨会话推送回复后合规替换通知 `compliance_replaced` 与自动标题更新 `thread_title`） |
| `idem:thread:create:{user_id}:{idempotency_key}` | Redis String (JSON) | `EX 300s` | 创建会话接口幂等去重缓存，防弱网重试产生重复空会话 |

---

## 4. Web & Android 统一接口契约

所有接口均要求 `Authorization: Bearer <access_token>`（缺省或失效返回 `401 UNAUTHORIZED`）。

### 4.1 HTTP 接口统一映射矩阵

| 能力 | Web REST 路径 | Android 统一映射路径 | 请求载荷 / Query | 响应契约 |
| :--- | :--- | :--- | :--- | :--- |
| **会话列表** | `GET /api/conversations?limit=50&offset=0` | `GET /api/chat-thread/list?limit=50&offset=0` | 可选 `limit`（默认 50，最大 200）、`offset` | Web：`ConversationDto[]`；Android：`{ "threads": ConversationDto[] }`（兼容旧端封装，DTO 字段统一） |
| **创建会话** | `POST /api/conversations` | `POST /api/chat-thread/create` | Header 可选 `Idempotency-Key`；Body：`{ "title"?: string, "model_id"?: string }` | `201 Created`（Web）/ `200 OK`（Android）返回 `ConversationDto` |
| **重命名会话** | `PATCH /api/conversations/{id}` | `POST /api/chat-thread/rename` | Web：`{ "title": string }`；Android：`{ "thread_id": uuid, "title": string }` | `200 OK` 返回更新后 `ConversationDto`（`title_source: "user"`） |
| **置顶/取消置顶** | `PATCH /api/conversations/{id}` 或 `PATCH /api/conversations/{id}/pin` | `POST /api/chat-thread/pin` | Web：`{ "pinned": boolean }`；Android：`{ "thread_id": uuid, "pinned": boolean }` | `200 OK` 返回更新后 `ConversationDto`（`updated_at` 保持不变） |
| **删除会话** | `DELETE /api/conversations/{id}` | `POST /api/chat-thread/delete` | Android：`{ "thread_id": uuid }` | `200 OK` `{ "deleted": true, "ok": true }` |
| **明文消息分页查询** | `GET /api/conversations/{id}/messages?before_seq=&limit=50` | `GET /api/chat-thread/messages?thread_id={id}&before_seq=&limit=50` | `before_seq`（可选，向前翻页）、`after_seq`（可选，向后增量）、`limit`（1..200，默认 50） | `200 OK` 返回 `ThreadMessagesResponse` |
| **管理员/内部合规更新** | `PATCH /api/conversations/{id}/messages/{msg_id}/compliance` | —（仅控制台/内部 Worker） | `{ "compliance_status": "passed\|flagged\|blocked", "expected"?: "...", "reason"?: string, "replacement_text"?: string }` | `200 OK` `{ "id", "compliance_status", "compliance_reason", "compliance_checked_at" }`；冲突返回 `409` |
| **用户级异步事件流** | `GET /api/chat/events` | `GET /api/chat/events` | Header 可选 `Last-Event-ID` | `text/event-stream`，推送 `ready`、`thread_title`、`compliance_replaced`、`: keepalive` |

### 4.2 核心 JSON Schema

#### `ConversationDto`
```json
{
  "id": "550e8400-e29b-41d4-a716-446655440000",
  "thread_id": "550e8400-e29b-41d4-a716-446655440000",
  "title": "Rust 网关重构方案",
  "title_source": "auto",
  "model_id": "mdl_deepseek_v3",
  "pinned": true,
  "is_pinned": true,
  "pinned_at": "2026-12-13T08:00:00Z",
  "created_at": "2026-12-13T07:30:00Z",
  "updated_at": "2026-12-13T08:10:00Z",
  "last_message_preview": "我们可以用单行 CAS SQL 替代 RunGate..."
}
```
> 注：同时输出 `id`/`thread_id` 与 `pinned`/`is_pinned` 兼容别名，避免 Web 与 Android 各自二次字段映射出错；后续版本统一收口到 `id`/`pinned`。

#### `ThreadMessagesResponse`
```json
{
  "thread_id": "550e8400-e29b-41d4-a716-446655440000",
  "messages": [
    {
      "id": "660e8400-e29b-41d4-a716-446655440001",
      "conversation_id": "550e8400-e29b-41d4-a716-446655440000",
      "run_id": "770e8400-e29b-41d4-a716-446655440002",
      "seq": 2,
      "role": "assistant",
      "content": "根据文档说明，配置位于第 3 页 [1]。",
      "reasoning_content": "先检索知识库确认配置项...",
      "model_id": "mdl_deepseek_v3",
      "compliance_status": "passed",
      "compliance": null,
      "citations": [
        {
          "id": "parent-uuid-1",
          "index": 1,
          "doc_id": "doc-uuid-1",
          "doc_title": "部署手册.pdf",
          "page_number": 3,
          "snippet": "网关监听地址由 GATEWAY_LISTEN_ADDR 控制",
          "score": 0.92
        }
      ],
      "tool_calls": [
        {
          "id": "tc-uuid-1",
          "call_id": "call_abc123",
          "tool_name": "search_knowledge_base",
          "arguments": { "query": "网关监听地址" },
          "result": { "hit_count": 1 },
          "status": "succeeded"
        }
      ],
      "duration_ms": 1420,
      "created_at": "2026-12-13T08:10:00Z"
    }
  ],
  "has_more": false,
  "next_before_seq": null,
  "pending_interrupt": null
}
```

### 4.3 本模块相关 SSE 事件帧契约

| `event` | `data` JSON 结构 | 触发时机 |
| :--- | :--- | :--- |
| `thread_title` | `{"type":"thread_title","thread_id":"<uuid>","title":"<str>","title_source":"auto"}` | 首轮对话 `apply_auto_title` 成功更新 DB 后推送 |
| `compliance_replaced` | `{"type":"compliance_replaced","thread_id":"<uuid>","message_id":"<uuid>","compliance":{"message_id":"<uuid>","reason_code":"<str>","reason_label":"<str>","replacement_text":"<str>","replaced_at":"<iso8601>"}}` | 异步合规审核判定 `flagged`/`blocked` 且 PG CAS 更新成功后推送，前端按 `message_id` 原地替换为 `ComplianceAlertCard` |

### 4.4 标准错误码表

| HTTP 状态码 | `error` 错误码 | 触发场景 |
| :--- | :--- | :--- |
| `400` | `INVALID_JSON` / `INVALID_TITLE` / `INVALID_STATUS` / `INVALID_PAGINATION` | 请求体非法、标题去空白后为空或超过 200 字符、非法合规状态或分页参数越界 |
| `401` | `UNAUTHORIZED` | 缺失或无效的 Bearer Token |
| `403` | `FORBIDDEN` | 访问/修改/删除非本人会话，或非管理员调用合规更新接口 |
| `404` | `CONVERSATION_NOT_FOUND` / `MESSAGE_NOT_FOUND` | 目标会话或消息不存在 |
| `409` | `COMPLIANCE_CAS_CONFLICT` | 合规状态并发 CAS 更新期望状态不匹配 |
| `500` | `DB_ERROR` | PostgreSQL 读写或事务提交失败（严禁吞错返回假成功） |

---

## 5. 关键流程、状态机与边界红线

### 5.1 目标代码文件拆分落点

- **后端（`crates/gateway-server/src/`）**：
  - `conversations/mod.rs`：领域结构体（`ThreadRecord`、`MessageRecord`、`ToolCallRecord`、`HitlRecord`、`ComplianceStatus`、`TitleSource`、`ConversationError`）与 `ConversationStore` trait。
  - `conversations/service.rs`：`ConversationService` 业务编排（归属校验、置顶、重命名、自动标题、合规 CAS + 事件扇出、幂等创建）。
  - `conversations/pg_store.rs`：从 `pg_stores.rs` 拆出的 `PgConversationStore`，实现完整参数化 SQL、单事务级联删除 + Outbox、`RETURNING` 真实 UUID/`seq`、分页查询与 `tool_calls`/`hitl_requests` 聚合。
  - `conversations/memory_store.rs`：单测专用 `InMemoryConversationStore`（严格模拟 PG 约束与排序语义）。
  - `http/conversations.rs`：统一承载 `/api/conversations/*` 与 `/api/chat-thread/*` 路由处理函数及 DTO 序列化。
- **前端（`frontend/src/features/chat/`）**：
  - `chatApi.ts`：补齐 `renameConversation`、`fetchConversationMessages(id, { beforeSeq, limit })` 分页参数与 `subscribeUserChatEvents`（`GET /api/chat/events`）。
  - `chatStore.ts`：移除 `local-*` 假会话降级，新增 `renameConversationLocal`、`prependMessagesPage`（向上翻页合并去重）、`applyThreadTitle` 及乐观更新失败回滚。
  - `components/ConversationSidebar.tsx`：新增行内重命名交互（Enter 提交 / Esc 取消）。
  - `components/MessageList.tsx`：新增顶部「加载更早消息」游标分页触发器，渲染持久化后的 `reasoning_content`、`tool_calls`、`citations`、`compliance` 与 `pending_interrupt`。

### 5.2 标题来源状态机与置顶排序不变量

```
[创建时未传 title] ──► default ("新会话")
                           │
                           ├──(首轮 AI 命名成功: WHERE title_source='default')──► auto
                           │                                                       │
                           └──(用户显式重命名)────────────────────────────────────┴──► user (终态，永不被 auto 覆盖)

[创建时显式传 title] ──► user
```

- **置顶不变量**：`set_pinned` 仅执行 `UPDATE conversation.threads SET pinned_at = CASE WHEN $1 THEN now() ELSE NULL END WHERE id = $2::uuid AND user_id = $3`。因为 `trg_threads_touch_updated_at` 的 `WHEN` 条件不包含 `pinned_at`，取消置顶后该会话精确回到其 `updated_at` 对应的历史活跃位置。

### 5.3 无锁原子合规更新流程

彻底告别 `f5a4fd9` 的「违规回写前争抢 `RunGate` 分布式写锁」：
1. 放行路径（`ComplianceVerdict::Pass`）：**0 次 DB 写入、0 次 Redis 推送**（直接 ACK）。
2. 违规路径（`ComplianceVerdict::Violation`）：
   - 执行单行原子条件更新（无任何会话级分布式锁）：
     ```sql
     UPDATE conversation.messages
     SET compliance_status = $1,
         compliance_reason = $2,
         compliance_checked_at = now(),
         content = COALESCE($3, content),
         metadata = metadata || $4::jsonb
     WHERE id = $5::uuid
       AND ($6::text IS NULL OR compliance_status = $6::text)
     RETURNING id, thread_id, user_id, compliance_status, compliance_reason, compliance_checked_at;
     ```
   - 若影响 0 行且消息存在，返回 `ConversationError::ComplianceCasConflict`（HTTP `409`）；若成功，立即向 `stream:chat:{thread_id}` 与 `stream:user:{user_id}:events` 写入 `compliance_replaced` 事件帧。
   - **并发安全性**：与正在进行的新一轮流式对话完全无锁并发，互不阻塞，且旧消息替换不影响新消息 `seq` 递增。

### 5.4 会话删除与并发控制
- **单事务级联删除**：在单个 PG 事务内按顺序执行 `DELETE`：`conversation.hitl_requests` → `conversation.tool_calls` → `conversation.messages` → `conversation.run_attempts` → `conversation.threads`，同时插入 `infra.outbox_events`（`routing_key = 'q.resource.cleanup'`）。
- **在途流联动**：删除前若该 `thread_id` 有在途运行（由 04 模块运行注册表查询），先置位其 `Arc<AtomicBool>` 取消信号中止推理，再提交删除事务，防止删除后异步写回产生孤儿消息。

### 5.5 零假回复与零静默降级红线
1. **严禁伪造本地会话**：`ChatWorkspace.tsx` 创建会话失败时必须弹出错误提示并保持无会话态，严禁生成 `local-*` 假 ID。
2. **严禁伪造数据库 ID 与吞错**：`PgConversationStore` 所有写操作必须检查 PG 执行结果，使用 `RETURNING` 获取真实 UUID 与 `seq`，失败一律返回 `Err(ConversationError::Db(...))` 映射为 HTTP `500`。
3. **严禁假合规更新**：`PgConversationStore::atomic_update_compliance_status` 必须真实落库 `conversation.messages`，严禁内存伪造返回。

---

## 6. 验收标准与测试矩阵

### 6.1 单元测试（`cargo test -p gateway-server` & `vitest`）
| 用例编号 | 测试对象 | 验证要点 |
| :--- | :--- | :--- |
| `CONV-UT-01` | 置顶排序与 `updated_at` 不变性 | 创建 3 个会话，置顶旧会话后排在首位；取消置顶后 `updated_at` 未被篡改且精确回归原顺序 |
| `CONV-UT-02` | 标题来源状态机 | `default` → `apply_auto_title` 成功变为 `auto`；再次 `apply_auto_title` 返回 `false`；`user` 状态下 `apply_auto_title` 永不覆盖 |
| `CONV-UT-03` | 无锁合规 CAS 并发 | 8 线程并发对同一消息执行 `expected=pending -> blocked` CAS，精确 1 次成功、7 次返回 `ComplianceCasConflict`，且仅触发 1 次 `compliance_replaced` 推送 |
| `CONV-UT-04` | 游标分页与去重 | 连续写入 120 条消息（`seq` 1..120），以 `limit=50` 分 3 页向前翻页，验证 `has_more`、`next_before_seq` 及总条数无遗漏/无重复 |
| `CONV-UT-05` | 前端 `chatStore` 回滚 | 模拟 `updateConversationPin` / `renameConversation` 失败，验证 UI 精确回滚；模拟 `createConversation` 失败，验证不产生 `local-*` 会话 |

### 6.2 集成测试（对接真实 PostgreSQL + Redis）
| 用例编号 | 测试场景 | 验证要点 |
| :--- | :--- | :--- |
| `CONV-IT-01` | `PgConversationStore` 全链路 CRUD | 验证 `conversation.threads` / `messages` / `tool_calls` / `hitl_requests` 真实落库与 `001_schema.sql` 所有 CHECK 约束通过（含 `compliance_status='passed'`） |
| `CONV-IT-02` | 多租户归属隔离 | 用户 B 携带合法 Token 访问/重命名/置顶/删除用户 A 的会话及拉取消息，全部返回 `403 FORBIDDEN` |
| `CONV-IT-03` | 逻辑外键级联删除 + Outbox | 删除含消息、工具调用、HITL、运行记录的会话后，5 张 `conversation.*` 表关联行全部归零，且 `infra.outbox_events` 存在对应 `q.resource.cleanup` 记录 |
| `CONV-IT-04` | Web & Android 双端契约对齐 | 分别通过 `/api/conversations/*` 与 `/api/chat-thread/*` 执行创建（带 `Idempotency-Key` 重放验证）、列表、重命名、置顶、分页消息查询、删除，返回契约完全符合第 4 节 |

### 6.3 端到端验收场景
1. **刷新无状态丢失**：在会话中完成含知识库引用与 HITL 挂起的对话后刷新浏览器，页面通过 `GET /api/conversations/{id}/messages` 完整还原历史消息、思维链折叠块、引用脚标高亮与未决 HITL 审批卡片。
2. **后台违规实时替换**：对话流结束后，异步合规 Worker 判定违规并执行无锁 CAS 更新 PG + 推送 `compliance_replaced`，前端在未刷新的情况下自动将原消息气泡替换为 `ComplianceAlertCard`，刷新后仍保持拦截态。
3. **置顶与自动命名并行无竞态**：用户新建默认会话后立即发送首条消息并手动重命名，首轮 AI 自动标题到达时因 `title_source='user'` 原子跳过，不覆盖用户自定义标题。
