# 04 - Agent 运行编排与长期记忆模块设计文档

> **版本**：v2.0（Rust/React 重构设计基线）  
> **更新日期**：2026-12-13  
> **对照基线**：历史提交 `f5a4fd9`、数据库冻结基线 `deploy/migrations/001_schema.sql`、当前 `crates/ai-runtime/src/{agent,workers}.rs`、`crates/gateway-server/src/{http,streams,llm,pg_stores}.rs` 与 `frontend/src/features/chat/`

---

## 1. 模块定位与边界

### 1.1 核心职责
本模块由 **Agent 运行编排**（`runs` + `ai_runtime::agent`）与 **长期记忆子系统**（`memory` + `ai_runtime::workers`）两部分组成，负责文字对话的完整推理生命周期与跨会话个性化记忆闭环：
1. **多角色模型路由（Role-Based Routing）**：基于用户在 `model_catalog.role_bindings` 配置的 `router`、`chitchat`、`normal`、`reviewer` 角色绑定，执行首轮/多轮意图分流（闲聊直出 vs 绑定工具的正常推理分支），并在首轮 `title_source = 'default'` 时顺带产出建议标题。
2. **轻量无锁 Agent Loop 与工具调用循环**：复用 `crates/ai-runtime/src/agent.rs` 的无锁循环，支持 OpenAI 兼容流式 `delta.content` / `delta.reasoning_content` / `delta.tool_calls` 增量解析、有界步数控制（默认 `max_steps = 8`）、工具执行与 `conversation.tool_calls` 全生命周期落库。
3. **运行尝试追踪与并发/取消控制**：每次发起或恢复对话均在 `conversation.run_attempts` 记录独立尝试（`start` / `resume`），维护 `running → completed | interrupted | cancelled | error` 终态与 `system.daily_metrics` 计数；提供 `Arc<AtomicBool>` 毫秒级主动取消与超时巡检回收。
4. **HITL 人工审批挂起与恢复**：当命中 `requires_approval = true` 的敏感工具或 `ask_human` 工具时，无锁挂起并将 `HitlSuspension` 快照落库 `conversation.hitl_requests`，前端渲染审批卡片；用户提交决策后通过流式恢复接口继续执行后续推理，不再持有任何会话锁。
5. **统一 SSE 增量推送与 `Last-Event-ID` 断线续传**：所有运行事件边生成边推送到 HTTP chunked SSE 流并同步写入 Redis Streams `stream:run:{run_id}` / `stream:chat:{thread_id}`，弱网断线后凭 `Last-Event-ID` 校验归属并增量追尾补拉。
6. **引用溯源 `citation` 事件闭环**：知识库检索工具 `search_knowledge_base` 返回的命中来源快照同步发射 `citation` SSE 事件，并持久化至 `conversation.messages.metadata.citations`，支撑前端脚标编号与右侧页码高亮定位。
7. **长期记忆异步提炼与 `<30ms` 召回注入**：每轮文字对话完成后经 Outbox → RabbitMQ `q.memory.extract` 异步抽取用户长期记忆落库 `memory.entries` + `memory.extraction_jobs` + Milvus；新轮次推理前通过 `FastMemoryRecallInjector` 在 `<30ms` 预算内召回相关记忆并注入 System Prompt。

### 1.2 明确不做什么（边界红线）
- **长期记忆与 RAG 严禁进入语音链路**：`deploy/migrations/001_schema.sql` 与 `docs/architecture.md` 明确冻结「长期记忆与知识库 RAG 仅用于文字聊天，不进入实时语音通话链路」。
- **不维护 LangGraph Checkpoint**：禁止引入任何图状态二进制序列化表；HITL 恢复所需上下文仅通过明文 `conversation.messages` + `conversation.hitl_requests.payload` 重建。
- **不持有合规审核写锁**：回复后合规审核通过 RabbitMQ `q.chat.compliance` 异步执行，放行 0 写库，违规时调用 03 模块无锁原子 CAS，不阻塞主对话流。
- **绝不生成假回复、假模型或假审批成功**：用户未配置模型/API Key、上游返回错误、工具执行失败或 HITL 审批不存在时，必须显式返回结构化错误，严禁兜底硬编码文案或返回假 `{"ok":true}`。

### 1.3 对外提供的 Rust Trait / Service 接口

#### (1) Agent 运行编排层（`crates/ai-runtime/src/agent.rs` + `crates/gateway-server/src/runs/`）
```rust
/// 运行尝试仓储 Trait（映射 conversation.run_attempts）
pub trait RunAttemptStore: Send + Sync {
    fn start_attempt(&self, run_id: &str, thread_id: &str, user_id: i64, operation: RunOperation) -> Result<RunAttemptRecord, RunError>;
    /// 幂等终态写入：仅更新 WHERE id = $1 AND status = 'running'
    fn finish_attempt(&self, run_id: &str, status: RunStatus, error_code: Option<&str>, error_message: Option<&str>) -> Result<bool, RunError>;
    fn get_attempt(&self, run_id: &str) -> Result<Option<RunAttemptRecord>, RunError>;
    /// 巡检回收失联超时 running 记录
    fn recover_stale_running(&self, older_than_secs: u64, active_run_ids: &[String]) -> Result<usize, RunError>;
}

/// 运行事件下沉回调（同步推送至实时 SSE 响应流 + Redis Streams）
pub trait RunEventSink: Send + Sync {
    fn emit(&self, event: RunEvent) -> Result<Option<StreamId>, RunError>;
}

/// 对话编排服务入口（由 gateway-server HTTP 路由调用）
pub trait ChatRunOrchestrator: Send + Sync {
    /// 启动新一轮文字对话（路由 -> 记忆注入 -> AgentLoop -> 落库 -> 投递合规与记忆抽取 Outbox）
    fn start_run(&self, principal: &AuthPrincipal, req: StartRunRequest, sink: &dyn RunEventSink) -> Result<RunSummary, RunError>;
    /// 提交 HITL 决策并流式恢复挂起的推理
    fn resume_hitl(&self, principal: &AuthPrincipal, req: ResumeHitlRequest, sink: &dyn RunEventSink) -> Result<RunSummary, RunError>;
    /// 毫秒级主动取消在途运行
    fn cancel_run(&self, principal: &AuthPrincipal, run_id: &str) -> Result<bool, RunError>;
}
```

#### (2) 长期记忆层（`crates/ai-runtime/src/workers.rs` + `crates/gateway-server/src/memory/`）
```rust
/// 对齐 memory.entries.category CHECK ('profile','preference','fact','project','instruction')
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryCategory { Profile, Preference, Fact, Project, Instruction }

/// 对齐 memory.entries 持久化仓储 Trait
pub trait MemoryEntryStore: Send + Sync {
    fn upsert_entries(&self, user_id: i64, thread_id: Option<&str>, source_message_id: Option<&str>, items: &[NewMemoryEntry]) -> Result<Vec<MemoryEntryRecord>, MemoryError>;
    fn list_active_by_user(&self, user_id: i64, limit: u32) -> Result<Vec<MemoryEntryRecord>, MemoryError>;
    fn update_status(&self, user_id: i64, entry_id: &str, status: MemoryStatus) -> Result<bool, MemoryError>;
    fn archive_by_thread(&self, thread_id: &str) -> Result<usize, MemoryError>;
    fn create_extraction_job(&self, user_id: i64, thread_id: &str, message_id: &str) -> Result<i64, MemoryError>;
    fn finish_extraction_job(&self, job_id: i64, status: &str, extracted_count: i32, error_message: Option<&str>) -> Result<(), MemoryError>;
}
```

### 1.4 跨模块依赖关系
- **依赖 03（会话管理模块）**：归属校验、读取历史明文消息、追加新消息、更新自动标题、刷新 `updated_at`。
- **依赖模型目录模块（`UserModelCatalogService`）**：按角色解析真实上游模型、解密平台 API Key、记录 `quota_used` 与 403 免费额度耗尽熔断标记 `quota_exhausted`。
- **依赖知识库 RAG 模块（`ai_runtime::rag::HybridRagPipeline`）**：通过 `search_knowledge_base` 工具执行稠密+稀疏混合召回与重排，返回来源快照用于 `citation` 事件。
- **依赖基础设施层**：`EventStreamHub`（Redis Streams 实时推送与断线续传）、`Outbox`（同事务投递 `q.chat.compliance` 与 `q.memory.extract`）。

---

## 2. 历史实现继承与现状缺口对照

| 能力维度 | `f5a4fd9` 历史实现 | 当前 Rust/React 现状 | 现状缺口与改造要求 |
| :--- | :--- | :--- | :--- |
| **真流式 SSE 与 `AgentLoop` 接入** | `router.py` 通过 `EventSourceResponse` 逐帧 `yield` SSE；图引擎边生成边推。 | `http.rs:885-974` 直接调单轮 `llm::stream_chat_completion`，先把所有 `chunks` 缓存在 `Vec<String>` 里等整轮结束再一次性打包返回 `HttpResponse::sse`，完全未接入 `ai_runtime::agent::AgentLoop`。 | **严重缺口**：假流式（首字延迟等于整轮耗时）、无工具循环、无法中途取消。<br>**改造**：升级 HTTP 服务支持 chunked 真流式写出，将 `handle_stream_message` 接入 `ChatRunOrchestrator` + `AgentLoop`。 |
| **多角色模型路由（`router`/`chitchat`/`normal`/`reviewer`）** | `IntentRouter` 先用 `router` 角色非流式判断 `chitchat` vs `normal` 并生成首轮 `title`（挂载知识库且显式要求检索时强制走 `normal`）；`model_resolver.py` 对 `router`/`reviewer` 自动关闭流式；`RunQuotaObserver` 估算 token 并执行 403 熔断。 | `pg_stores.rs:61-71` 已定义 `ALLOWED_ROLES`，但 `resolve_chat_target` 仅静态取 `normal → chitchat → 首模型`，无 `IntentRouter`、无 `disable_thinking` 透传、无额度记账/熔断。 | **缺口**：多角色分流与额度治理未落地。<br>**改造**：实现 `IntentRouter`（带超时快速降级至 `normal`），支持请求级角色模型覆盖，并在请求体透传 `disable_thinking`（如 DashScope `enable_thinking: false`）与回写 `quota_used`/`quota_exhausted`。 |
| **工具调用循环与 `conversation.tool_calls` 落库** | 支持 `search_knowledge_base` 与 `ask_human` 工具，调用及结果随事件推送并投影到历史。 | `ai-runtime/src/agent.rs` 已实现 `AgentLoop` 与 `ToolRegistry`，但 `llm.rs` 仅解析 `delta.content`/`reasoning_content`（且混为一体），不支持 OpenAI `delta.tool_calls` 增量拼装；`PgConversationStore::append_tool_call`/`list_tool_calls` 为空实现。 | **缺口**：工具调用端到端未打通且未落库。<br>**改造**：在 `OpenAiSseLlmClient` 补齐 `delta.tool_calls` 与 `reasoning_content` 分离解析；实现 `PgConversationStore` 对 `conversation.tool_calls` 的 `INSERT`/`UPDATE`（`pending→running→succeeded/failed/cancelled`）。 |
| **`conversation.run_attempts` 状态追踪** | `RunAttemptRepository` 提供 `start`、`finish`（幂等终态 + `daily_metrics` 计数）与 `recover_stale_running`（30 分钟失联巡检）。 | `001_schema.sql` 已建表且有 `ck_run_attempts_finished_consistency` 约束，但 Rust 代码中**零引用**该表。 | **缺口**：运行尝试审计、指标统计与失联回收完全缺失。<br>**改造**：实现 `PgRunAttemptStore` 并在每轮 `start`/`resume` 生命周期闭环写入。 |
| **`conversation.hitl_requests` 挂起与恢复** | `ask_human` 触发 LangGraph `interrupt`，`POST /api/chat/resume` 携带 `interrupt_id` + `decision` 恢复执行并返回 SSE 流。 | `agent.rs` 已有 `HitlSuspension` 与 `resume_hitl`，但 `http.rs:393-398` 的 `POST /api/approvals/{id}/decision` 仅为硬编码桩 `{"ok":true}`！`PgConversationStore` 的 `append_hitl`/`decide_hitl`/`list_hitl` 均为空实现。 | **严重缺口**：HITL 审批是假成功桩，违反零假回复红线，且无法恢复推理。<br>**改造**：挂起时落库 `conversation.hitl_requests`（保存 `HitlSuspension` 快照于 `payload`）；决策接口校验归属与 `status='pending'`，原子更新决策并流式执行 `AgentLoop::resume_hitl`。 |
| **SSE `Last-Event-ID` 断线续传与取消停止** | `stream_buffer.py` 将事件写入 Redis Stream（`MAXLEN ~2000`, `TTL 600s`），`GET /api/chat/runs/{run_id}/events` 校验 `run_id` 归属后阻塞追尾直到 `done`。 | `streams.rs` 实现了 `EventStreamHub`，但 `handle_stream_message` 从未向其写事件；`EventKind` 仅有 5 种；`GET /api/streams/{topic}` **未做鉴权和归属校验**；后端无取消运行端点，前端点击「停止」仅本地 `abort()` 未通知服务端。 | **严重缺口**：断线续传无数据、replay 接口存在未鉴权越权漏洞、无服务端取消。<br>**改造**：全量运行事件同步写入 `stream:run:{run_id}`；`GET /api/chat/runs/{run_id}/events` 强制鉴权+归属校验+`XREAD BLOCK` 追尾；新增 `POST /api/conversations/{id}/runs/{run_id}:cancel`。 |
| **长期记忆异步抽取与 `<30ms` 召回注入** | `f5a4fd9` 无长期记忆模块（v2 新增）。 | `001_schema.sql` 已建 `memory.entries` 与 `memory.extraction_jobs`；`ai-runtime/src/workers.rs` 已有 `MemoryExtractWorker` 与 `FastMemoryRecallInjector`（30ms 预算），但未接入 PG/Milvus/RabbitMQ 与对话主链路，且 `importance` 类型为 `u8(1..=10)` 与 DB `real(0..=1)` 不一致。 | **缺口**：长期记忆停留在内存单测态，未接入生产主链路。<br>**改造**：对齐字段类型与 `category` 枚举；对话完成经 Outbox 投递 `q.memory.extract`；文字对话开场调用 `FastMemoryRecallInjector`（严禁语音链路调用）。 |
| **引用溯源 `citation` 事件** | `search_knowledge_base` 返回 `KnowledgeSource`，前端 `citations.ts` 按正文首次出现顺序编号 `[1],[2]` 并定位摘录。 | 前端 `chatApi.ts`/`chatStore.ts`/`MessageList.tsx` 已完整支持 `citation` 事件与右侧页码高亮抽屉，但后端从未发射 `citation` 事件，也未持久化到 `messages.metadata`。 | **缺口**：前端已就绪但后端无输出。<br>**改造**：`search_knowledge_base` 执行完成后发射 `citation` 事件并写入 `conversation.messages.metadata.citations`。 |

---

## 3. 数据模型与存储映射

### 3.1 PostgreSQL 表结构与约束（严格对齐 `deploy/migrations/001_schema.sql`）

#### (1) `conversation.run_attempts`（执行尝试追踪表）
| 字段 | 类型与约束 | 说明 |
| :--- | :--- | :--- |
| `id` | `uuid PRIMARY KEY DEFAULT gen_random_uuid()` | 单次运行尝试 ID（`run_id`） |
| `thread_id` | `uuid NOT NULL` | 逻辑外键 → `conversation.threads.id` |
| `user_id` | `bigint NOT NULL` | 逻辑外键 → `identity.users.id`（免 JOIN 快速鉴权） |
| `agent_version` | `text NOT NULL DEFAULT 'v2'` | Agent 编排版本号 |
| `operation` | `varchar(16) NOT NULL CHECK (IN ('start','resume'))` | 发起新轮次或 HITL 恢复 |
| `status` | `varchar(16) NOT NULL CHECK (IN ('running','completed','interrupted','cancelled','error'))` | 运行终态机 |
| `error_code` / `error_message` | `varchar(64)` / `varchar(1000)` | 失败时的结构化错误码与详情 |
| `created_at` / `finished_at` | `timestamptz` | 强约束 `ck_run_attempts_finished_consistency`: `(status = 'running') = (finished_at IS NULL)`；`ck_run_attempts_finished_after_created`: `finished_at >= created_at` |

- **索引**：`ix_run_attempts_thread_time (thread_id, created_at)`、`ix_run_attempts_user_created (user_id, created_at DESC)`、`ix_run_attempts_running_created (created_at) WHERE status = 'running'`。

#### (2) `conversation.tool_calls`（工具调用记录表）
| 字段 | 类型与约束 | 说明 |
| :--- | :--- | :--- |
| `id` | `uuid PRIMARY KEY DEFAULT gen_random_uuid()` | 工具调用记录主键 |
| `thread_id` / `run_id` / `message_id` | `uuid` | 逻辑外键分别关联会话、运行尝试与助手消息 |
| `call_id` | `varchar(120) NOT NULL` | 上游 LLM 返回的 `tool_call.id` |
| `tool_name` | `varchar(120) NOT NULL CHECK (length(btrim(tool_name)) > 0)` | 工具名称（如 `search_knowledge_base`、`ask_human`） |
| `arguments` | `jsonb NOT NULL DEFAULT '{}'::jsonb` | 结构化入参 |
| `result` | `jsonb NULL` | 工具执行输出（含知识检索 `sources` 快照） |
| `status` | `varchar(20) NOT NULL DEFAULT 'pending' CHECK (IN ('pending','running','succeeded','failed','cancelled'))` | 调用状态 |
| `error_message` | `varchar(1000) NULL` | 失败详情 |
| `started_at` / `finished_at` / `created_at` | `timestamptz` | 耗时与审计时间戳 |

#### (3) `conversation.hitl_requests`（人工审批与挂起快照表）
| 字段 | 类型与约束 | 说明 |
| :--- | :--- | :--- |
| `id` | `uuid PRIMARY KEY DEFAULT gen_random_uuid()` | 审批/中断 ID（`approval_id` / `interrupt_id`） |
| `thread_id` / `run_id` / `message_id` / `user_id` | `uuid` / `bigint` | 逻辑外键归属关系 |
| `action_type` | `varchar(64) NOT NULL CHECK (length(btrim(action_type)) > 0)` | 交互类型：`approval` / `edit` / `input` |
| `payload` | `jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (jsonb_typeof(payload) = 'object')` | 包含展示载荷（`tool_name`, `summary`, `arguments`, `risk_level`, `options`, `multi_select`）及内部无锁恢复快照 `_suspension`（`step`, `pending_calls`, `kb_ids`, `model_overrides`, `accumulated_usage`） |
| `status` | `varchar(20) NOT NULL DEFAULT 'pending' CHECK (IN ('pending','approved','rejected','expired'))` | 审批状态 |
| `compliance_status` / `compliance_reason` | `varchar(20)` / `varchar(500)` | HITL 卡片自身合规状态 |
| `decision_by` / `decision_note` / `decided_at` | `bigint` / `varchar(500)` / `timestamptz` | 决策人、备注与时间 |

#### (4) `memory.entries` 与 `memory.extraction_jobs`（长期记忆表）
- **`memory.entries`**：
  - `id (uuid PK)`、`user_id (bigint NOT NULL)`、`thread_id (uuid NULL)`、`source_message_id (uuid NULL)`
  - `category varchar(40) NOT NULL DEFAULT 'fact' CHECK (IN ('profile','preference','fact','project','instruction'))`
  - `content text NOT NULL CHECK (length(btrim(content)) > 0)`
  - `importance real NOT NULL DEFAULT 0.5 CHECK (importance >= 0 AND importance <= 1)`
  - `milvus_id varchar(128) NULL`（Milvus 记忆集合向量主键，仅用于文字聊天语义召回）
  - `status varchar(20) NOT NULL DEFAULT 'active' CHECK (IN ('active','archived','deleted'))`
  - 索引：`ix_memory_entries_owner_status (user_id, status, updated_at DESC)`、`ix_memory_entries_thread (thread_id) WHERE thread_id IS NOT NULL`。
- **`memory.extraction_jobs`**：
  - `id (bigint IDENTITY PK)`、`user_id`、`thread_id`、`message_id`
  - `status varchar(20) NOT NULL DEFAULT 'queued' CHECK (IN ('queued','running','succeeded','failed'))`
  - `extracted_count integer NOT NULL DEFAULT 0 CHECK (extracted_count >= 0)`、`error_message varchar(1000)`、`created_at`、`finished_at`
  - 索引：`ix_memory_extraction_jobs_thread (thread_id, id DESC)`。

### 3.2 Redis Streams 与运行时 Key 设计

| Key 模式 | 数据结构 | TTL / 上限 | 用途 |
| :--- | :--- | :--- | :--- |
| `stream:run:{run_id}` | Redis Stream | `MAXLEN ~ 2000`, `EX 600s` | 单次运行完整 SSE 事件缓冲，供 `Last-Event-ID` 断线续传精确补拉 |
| `run:meta:{run_id}` | Redis String (JSON) | `EX 600s` | 缓存 `{"user_id":123,"thread_id":"..."}`，供断线续传 O(1) 归属校验（未命中回源 `conversation.run_attempts`） |
| `run:active:{thread_id}` | Redis String (`run_id`) | `EX 180s`（运行期心跳续期） | 单会话轻量级运行互斥标志（仅防止同一会话并发发起两轮对话造成 `seq` 乱序，**绝不用于合规写锁**） |
| `mem:hot:{user_id}` | Redis String (JSON) / 进程内 `FastMemoryRecallInjector` LRU | `EX 1800s` | 用户活跃长期记忆热缓存（Top 50 活跃条目），保障 `<30ms` 召回预算 |

---

## 4. Web & Android 统一接口契约

### 4.1 HTTP 接口契约

| 能力 | Web 路径 | Android 统一路径 | 请求体 / Header | 响应 |
| :--- | :--- | :--- | :--- | :--- |
| **发起流式对话** | `POST /api/conversations/{id}/messages:stream` | `POST /api/chat/stream` | `{ "thread_id"?: uuid, "content": string(1..16000), "model_id"?: string, "models"?: Record<role, model_id>, "kb_ids"?: uuid[] }`（Android 字段 `message` 兼容映射至 `content`） | `200 OK` `text/event-stream` 增量流式推送 |
| **提交 HITL 决策并恢复** | `POST /api/approvals/{approval_id}/decision` | `POST /api/chat/resume` | `{ "decision": "approved\|rejected\|edit\|input", "comment"?: string, "edited_arguments"?: object, "selected"?: string[] }`（Header `Accept: text/event-stream` 时直接流式返回恢复执行；JSON 模式返回 `{ "approval_id", "run_id", "status" }` 并可通过 `run_id` 订阅流） | `200 OK` `text/event-stream` 或 JSON |
| **断线续传补拉** | `GET /api/chat/runs/{run_id}/events` | `GET /api/chat/runs/{run_id}/events` | Header `Last-Event-ID` 或 Query `last_event_id`（默认 `0-0`） | `200 OK` `text/event-stream`，校验 `run_id` 归属后阻塞追尾至 `run_completed` / `error` |
| **主动取消运行** | `POST /api/conversations/{id}/runs/{run_id}:cancel` | `POST /api/chat/runs/{run_id}/cancel` | 空 Body | `200 OK` `{ "run_id": uuid, "cancelled": true }` |
| **长期记忆列表/管理** | `GET /api/memory/entries`、`DELETE /api/memory/entries/{entry_id}` | 同 Web 路径 | Query 可选 `category`、`limit` | `200 OK` 返回用户可见的活跃长期记忆列表 / 软删确认 |

### 4.2 统一 SSE 事件帧类型与 JSON Schema

每帧均携带 Redis Stream Entry ID（`id: <ms>-<seq>`）、事件名（`event: <type>`）与 JSON 数据（`data: {...}`）：

| `event` | `data` JSON Schema | 说明 |
| :--- | :--- | :--- |
| `run_started` | `{"type":"run_started","run_id":"<uuid>","thread_id":"<uuid>","message_id":"<uuid>","branch":"normal\|chitchat","model_id":"<str>"}` | 首帧：携带真实 PG `run_id` 与预分配 `assistant` 消息 UUID |
| `reasoning_delta` | `{"type":"reasoning_delta","message_id":"<uuid>","text":"<str>"}` | 思考模型思维链增量文本（与正文严格分离） |
| `delta` | `{"type":"delta","message_id":"<uuid>","text":"<str>"}` | 助手正文增量文本 |
| `tool_call` | `{"type":"tool_call","message_id":"<uuid>","tool_call_id":"<str>","tool_name":"<str>","arguments":{...},"status":"running"}` | 工具开始调用 |
| `tool_result` | `{"type":"tool_result","message_id":"<uuid>","tool_call_id":"<str>","tool_name":"<str>","status":"succeeded\|failed","summary":"<str>"}` | 工具执行完成 |
| `citation` | `{"type":"citation","message_id":"<uuid>","citation":{"id":"<parent_id>","index":1,"doc_id":"<uuid>","doc_title":"<str>","page_number":3,"snippet":"<str>","score":0.92}}` | 知识库检索来源快照（与前端 `CitationRef` 1:1 对齐） |
| `hitl_request` | `{"type":"hitl_request","message_id":"<uuid>","payload":{"approval_id":"<uuid>","run_id":"<uuid>","tool_name":"<str>","summary":"<str>","arguments":{...},"risk_level":"low\|medium\|high","status":"pending"}}` | 触发人工审批挂起，随后发送 `run_completed`（`finish_reason: "interrupted"`） |
| `thread_title` | `{"type":"thread_title","thread_id":"<uuid>","title":"<str>","title_source":"auto"}` | 首轮自动命名生效 |
| `compliance_replaced` | `{"type":"compliance_replaced","message_id":"<uuid>","compliance":{"message_id":"<uuid>","reason_code":"<str>","reason_label":"<str>","replacement_text":"<str>","replaced_at":"<iso8601>"}}` | 异步合规审核触发违规替换 |
| `run_completed` | `{"type":"run_completed","run_id":"<uuid>","message_id":"<uuid>","finish_reason":"stop\|interrupted\|cancelled","duration_ms":1280,"usage":{"prompt_tokens":320,"completion_tokens":180}}` | 终态帧，客户端收到后结束流式状态 |
| `error` | `{"type":"error","code":"<ERROR_CODE>","message":"<str>","run_id":"<uuid>"}` | 显式错误帧（上游报错、配额耗尽、超时、步数超限等） |

### 4.3 标准错误码表

| HTTP 状态码 | `error` 错误码 | 触发场景 |
| :--- | :--- | :--- |
| `400` | `EMPTY_CONTENT` / `CONTENT_TOO_LONG` / `NO_MODEL_CONFIGURED` / `INVALID_LAST_EVENT_ID` | 内容为空或超 16000 字、用户未配置模型/API Key、非法续传游标 |
| `403` | `FORBIDDEN` / `MODEL_QUOTA_EXHAUSTED` | 越权操作非本人会话/审批/运行流，或模型免费额度已耗尽触发熔断 |
| `404` | `CONVERSATION_NOT_FOUND` / `RUN_STREAM_NOT_FOUND` / `HITL_NOT_FOUND` | 会话不存在、运行流已过期或无权限、审批记录不存在 |
| `409` | `THREAD_BUSY` / `HITL_ALREADY_DECIDED` / `THREAD_INTERRUPTED` | 同一会话已有活跃运行、重复提交审批决策、存在未决 HITL 时直接发新消息 |
| `429` | `RATE_LIMITED` | 超过单用户每分钟对话运行频控 |
| `502` | `UPSTREAM_LLM_ERROR` | 上游 LLM 平台鉴权失败、超时或返回错误（透传真实错误原因） |

---

## 5. 关键流程、状态机与边界红线

### 5.1 目标代码文件拆分落点

- **`crates/ai-runtime/src/`**：
  - `agent.rs`：扩展 `LlmEvent::ReasoningToken(String)`、`AgentLoop` 支持 `on_event(&mut dyn FnMut(AgentStreamEvent))` 回调（向外暴露 `ToolCall` / `ToolResult` / `Citation` / `HitlSuspended`），保持零锁纯状态推进。
  - `router.rs`（新增）：`IntentRouter`，调用 `router` 角色模型执行非流式意图分流（`chitchat` vs `normal`）与首轮标题提取，含 3s 超时与显式检索词短路规则。
  - `prod_adapters.rs`：升级 `OpenAiSseLlmClient` 支持 `delta.reasoning_content` 分离解析与 `delta.tool_calls` 分片聚合、`disable_thinking` 参数注入、以及 `Arc<AtomicBool>` 实时中断读流。
  - `workers.rs`：对齐 `UserMemoryItem` 字段（`category: MemoryCategory`、`importance: f32 (0.0..=1.0)`），实现 `PgMemoryStore` 适配对接 `memory.entries` / `memory.extraction_jobs` 与 Milvus 写入。
- **`crates/gateway-server/src/`**：
  - `runs/mod.rs`、`runs/orchestrator.rs`：`ChatRunOrchestrator` 完整编排（并发互斥 → `run_attempts` 落库 → `<30ms` 记忆召回 → `IntentRouter` → `AgentLoop` → 落盘消息/工具/HITL → Outbox 投递合规与记忆抽取）。
  - `runs/pg_attempts.rs`：`PgRunAttemptStore` 与后台滞留 `running` 巡检任务。
  - `runs/registry.rs`：进程内活跃运行注册表 `DashMap/RwLock<HashMap<run_id, Arc<AtomicBool>>>`，承接 `:cancel` 毫秒级取消。
  - `streams.rs`：扩展 `EventKind` 覆盖第 4.2 节全部事件；`EventStreamHub` 新增 `run_stream_key(run_id)`、`register_run_meta`、`verify_run_owner` 与阻塞追尾 `replay_blocking`。
  - `http/runs.rs`：实现真 chunked SSE 响应写出（不再缓冲整轮文本）、鉴权后的 `GET /api/chat/runs/{run_id}/events`、真实 `POST /api/approvals/{id}/decision` 与 `POST /api/chat/resume`。
- **`frontend/src/features/chat/`**：
  - `chatApi.ts`：新增 `cancelChatRun(convId, runId)`、`resumeChatRunEvents(runId, lastEventId)`；`streamChatMessage` 补齐 `reasoning_delta`、`tool_call`、`tool_result`、`thread_title` 解析；重连时自动切换至 `GET /api/chat/runs/{runId}/events`（而非重发 `POST messages:stream` 造成重复提问！）。
  - `chatStore.ts`：在 `StreamingDraft` 中记录 `runId`、`reasoningContent`、`activeToolCalls`，停止生成时同步调用服务端 `:cancel`。

### 5.2 运行编排主流程与状态机

```
               ┌──────────────────────────────────────────────────┐
               │ POST /api/conversations/{id}/messages:stream     │
               └──────────────────────┬───────────────────────────┘
                                      ▼
  [1] 鉴权 + 频控 + 归属校验 + 检查无未决 HITL + 获取 run:active:{thread_id} 互斥标志
                                      ▼
  [2] 解析用户模型目录（零假模型：无可用模型/无 API Key 直接返回 400 NO_MODEL_CONFIGURED）
                                      ▼
  [3] 写 conversation.run_attempts (operation='start', status='running')
      + 写 user 消息至 conversation.messages (RETURNING id, seq)
                                      ▼
  [4] 文字通道执行 FastMemoryRecallInjector (<30ms 预算，超时跳过不阻塞主链路)
      → 注入 <user_long_term_memory> 至 System Prompt（语音通道硬禁止）
                                      ▼
  [5] IntentRouter (router 角色，非流式，3s 超时降级 normal)
      → 决定 branch (chitchat | normal) + 首轮建议 title（若 title_source='default' 则异步 apply_auto_title 并推 thread_title）
                                      ▼
  [6] 推送 run_started ──► 进入 AgentLoop (max_steps = 8)
      ├─ 流式推 reasoning_delta / delta（同步 XADD stream:run:{run_id}）
      ├─ 命中普通工具（如 search_knowledge_base）：写 tool_calls(running) → 执行 → 写 tool_calls(succeeded) + 推 tool_result & citation → 继续循环
      └─ 命中 HITL 工具（requires_approval=true / ask_human）：
           写 conversation.hitl_requests(status='pending', payload 含 _suspension)
           → 推 hitl_request → 写 run_attempts(status='interrupted') → 推 run_completed(interrupted) → 释放互斥标志
                                      ▼
  [7] 正常完成：写 assistant 明文消息（含 reasoning_content / model_id / metadata.citations）
      + 写 run_attempts(status='completed') + 更新 model_catalog.models.quota_used
      + 同事务写 infra.outbox_events:
          a) routing_key='q.chat.compliance'（回复后异步合规审核）
          b) routing_key='q.memory.extract'（长期记忆异步提炼）
      → 推 run_completed(stop) → 释放互斥标志
```

### 5.3 HITL 挂起与无锁恢复状态机

```
conversation.hitl_requests.status:
  pending ──(用户批准/编辑参数)──► approved ──► 新建 run_attempts(operation='resume') ──► AgentLoop::resume_hitl
     │
     ├──(用户拒绝)───────────────► rejected ──► 注入拒绝理由给 LLM ──► AgentLoop::resume_hitl 继续生成替代答复
     │
     └──(超过 24h 未处理巡检)────► expired  ──► 允许用户发起新对话
```

- **幂等防重**：提交决策时执行条件更新 `UPDATE conversation.hitl_requests SET status = $1, decision_by = $2, decision_note = $3, decided_at = now() WHERE id = $4::uuid AND user_id = $2 AND status = 'pending' RETURNING *`；影响 0 行直接返回 `409 HITL_ALREADY_DECIDED`，绝不重复执行工具。

### 5.4 长期记忆异步抽取与 `<30ms` 召回预算控制
1. **写入链路（完全离线异步）**：
   - `q.memory.extract` 消费者 `MemoryExtractWorker` 消费消息后，先写入 `memory.extraction_jobs(status='running')`。
   - 调用用户配置的 `normal`/`router` 模型提炼结构化事实（含 `category` 与 `importance ∈ [0.0, 1.0]`），去重后写入 `memory.entries`，生成向量写入 Milvus 记忆集合并回填 `milvus_id`，同时热更新 `FastMemoryRecallInjector` 与 Redis `mem:hot:{user_id}`。
   - 更新 `memory.extraction_jobs(status='succeeded', extracted_count=N, finished_at=now())`；若无值得记住的新事实则 `extracted_count = 0` 直接 ACK。
2. **召回链路（严格 `<30ms` 硬预算）**：
   - 仅在 `ChatChannel::Text` 调用；优先读进程内 `FastMemoryRecallInjector` 热缓存（通常 `<1ms`），未命中则在剩余预算内查 Redis `mem:hot:{user_id}` 或 PG `memory.entries`（Top 50 活跃条目）。
   - 若耗时达到 30ms 预算，立即截断回源并以降级空记忆继续推理（**永不阻塞首字延迟**），并记录 `memory_recall_budget_exceeded` 指标。

### 5.5 取消、超时、并发控制与零假回复红线
- **真取消**：前端点击「停止」同时触发 `AbortController.abort()` 与 `POST /api/conversations/{id}/runs/{run_id}:cancel`；服务端立即置位 `AtomicBool`，中断上游 LLM 读取流、落盘已生成的部分正文（标注 `metadata.cancelled = true`）、将 `run_attempts` 置为 `cancelled` 并释放 `run:active:{thread_id}`。
- **断线续传防重发**：前端 `sseStream.ts` 在收到 `run_started` 拿到 `run_id` 后，若发生网络闪断，重连目标**必须**切换为 `GET /api/chat/runs/{run_id}/events`（携带 `Last-Event-ID`），严禁重新 `POST messages:stream` 造成重复扣费与重复消息。
- **超时与失联巡检**：单次 LLM 上游首包超时 30s、整轮总超时 180s；后台每 5 分钟执行 `recover_stale_running(30min)`，跳过仍在活跃注册表中的运行，将其余失联 `running` 尝试标记为 `error (STALE_RUN_RECOVERED)`。
- **零假回复红线**：
  1. 必须彻底移除 `http.rs` 中 `POST /api/approvals/{id}/decision` 的硬编码 `{"ok":true}` 桩。
  2. 上游返回 HTTP 4xx/5xx、空内容或网络断开时，向客户端发送明确 `error` 帧并将 `run_attempts` 记为 `error`，严禁伪造安抚性助手回复落库。
  3. 模型返回 `403` 免费额度耗尽时，标记 `model_catalog.models.quota_exhausted = true` 并向前端返回 `MODEL_QUOTA_EXHAUSTED`。

---

## 6. 验收标准与测试矩阵

### 6.1 单元测试（`cargo test -p ai-runtime -p gateway-server`）
| 用例编号 | 测试对象 | 验证要点 |
| :--- | :--- | :--- |
| `RUN-UT-01` | `IntentRouter` 分流与降级 | 闲聊输入路由至 `chitchat`；挂载知识库且含检索词强制路由至 `normal`；`router` 模型超时/报错时自动降级 `normal` 且不中断对话 |
| `RUN-UT-02` | `AgentLoop` 工具循环与步数上限 | 模拟 2 轮工具调用后输出最终答案，验证 `tool_calls` 状态流转与 `citation` 产出；模拟死循环工具触发 `MaxStepsExceeded(8)` |
| `RUN-UT-03` | HITL 挂起与批准/拒绝恢复 | 命中 `requires_approval=true` 工具时返回 `Suspended` 且不执行工具；批准（含编辑参数）后执行工具并继续推理；拒绝后将理由反馈 LLM 完成收口 |
| `RUN-UT-04` | `FastMemoryRecallInjector` `<30ms` 预算 | 50 条用户记忆下召回并格式化 `<user_long_term_memory>` 耗时 `<5ms`（`within_budget=true`）；模拟慢存储超 30ms 时不阻塞主链路 |
| `RUN-UT-05` | 语音通道隔离断言 | 验证 `ChatChannel::Voice` 下长期记忆注入与 RAG 工具注册均被硬跳过，合规审核默认跳过（0 DB 写） |

### 6.2 集成测试（PostgreSQL + Redis + RabbitMQ + Mock 上游 LLM）
| 用例编号 | 测试场景 | 验证要点 |
| :--- | :--- | :--- |
| `RUN-IT-01` | 真流式增量推送与 `run_attempts` 闭环 | 验证首帧 `run_started` 与首批 `delta` 在上游结束前即到达客户端；结束后 `conversation.run_attempts` 为 `completed` 且 `finished_at IS NOT NULL`，`outbox_events` 含 `q.chat.compliance` 与 `q.memory.extract` |
| `RUN-IT-02` | `Last-Event-ID` 断线续传与越权拦截 | 模拟流式推送中途断开，使用 `GET /api/chat/runs/{run_id}/events` + `Last-Event-ID` 无遗漏补拉剩余帧直至 `run_completed`；其他用户访问同一 `run_id` 返回 `404 RUN_STREAM_NOT_FOUND` |
| `RUN-IT-03` | HITL 持久化与幂等防重 | 挂起后检查 `conversation.hitl_requests` 状态为 `pending`；首次提交 `approved` 成功恢复并流式输出；二次重复提交同一 `approval_id` 返回 `409 HITL_ALREADY_DECIDED` |
| `RUN-IT-04` | 长期记忆异步提炼全链路 | `MemoryExtractWorker` 消费 `q.memory.extract` 后，`memory.entries` 与 `memory.extraction_jobs(succeeded)` 真实落库且 `importance ∈ [0,1]`；下一轮对话 System Prompt 成功注入该记忆 |
| `RUN-IT-05` | 零假回复与取消停止 | 未配置模型时返回 `400 NO_MODEL_CONFIGURED`；上游 502 时发 `error` 帧且不写假助手消息；流式生成中调用 `:cancel` 在 200ms 内中止上游并落终态 `cancelled` |

### 6.3 端到端验收场景
1. **知识库检索 + 引用溯源全链路**：用户在聊天页勾选知识库提问，前端实时展示工具调用进度、`citation` 脚标与流式正文；点击 `[1]` 打开右侧页码高亮抽屉；刷新页面后引用与正文完整保留。
2. **HITL 跨刷新恢复**：触发需人工审批的工具后立即刷新浏览器，页面通过 `pending_interrupt` 自动还原审批卡片；点击「批准执行」后前端无缝接续流式生成最终回复。
3. **跨会话长期记忆生效**：用户在会话 A 告知「我偏好用 Rust 写零依赖后端」，待后台 `q.memory.extract` 完成后新建会话 B 提问「帮我设计一个网关」，助手在不重复告知的前提下自然采用 Rust 方案（且语音通话模式不触发该记忆注入）。
