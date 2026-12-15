# agent-react 模块设计文档导航与演进路线

> **文档日期**：2026-12-13  
> **配套总纲**：[`../architecture-design.md`](../architecture-design.md)  
> **数据权威**：[`../../deploy/migrations/001_schema.sql`](../../deploy/migrations/001_schema.sql)（7 Schema / 33 表）

---

## 1. 模块文档导航表（9 份）

本目录按领域垂直切分（8 个业务模块 + 1 个基础设施与可靠性模块），与 [`../architecture-design.md`](../architecture-design.md) 中的 Rust 目标目录树及 PostgreSQL 所有权矩阵一一对应：

| 序号 | 模块文档 | 对应代码域（后端 / 前端） | 独占写入数据表（PG Owner） | 核心职责范围 |
| :-: | :--- | :--- | :--- | :--- |
| 01 | [`01-auth.md`](./01-auth.md) | `modules/auth` / `features/auth` | `identity.{users,sessions,refresh_tokens}`（注册时赋 `user_roles` 默认角色） | 邮箱验证码注册/登录、HS256 JWT、可撤销会话与 Refresh Token 单次轮换、RBAC 鉴权中间件、SEC-01/SEC-02 基础安全约束。 |
| 02 | [`02-models.md`](./02-models.md) | `modules/models` / `features/models` | `model_catalog.{platforms,models,role_bindings,revision}` | 用户自带平台与 API Key（SEC-01 落库 / SEC-02 传输）、模型参数配置、职责绑定、免费额度追踪、百炼目录同步与引用守卫（`reference_guard`）。 |
| 03 | [`03-conversations.md`](./03-conversations.md) | `modules/conversations` / `features/chat`（会话侧栏与消息列表） | `conversation.threads`（协同清理 `conversation.messages`） | 会话线程 CRUD、置顶、重命名、自动标题、明文历史消息分页查询，以及 Android `/api/chat-thread/*` 兼容接口。 |
| 04 | [`04-runs.md`](./04-runs.md) | `modules/runs` + `ai-runtime/{agent,workers}` / `features/chat` + `features/diagnostics` | `conversation.{run_attempts,messages,tool_calls,hitl_requests}`、`memory.{entries,extraction_jobs}` | 轻量无锁 `AgentLoop`、流式 SSE 对话与 `Last-Event-ID` 续传、工具调用、HITL 审批/参数编辑/用户输入恢复、异步合规审核（放行 0 写库，违规 CAS）与长期记忆提炼/召回。 |
| 05 | [`05-knowledge.md`](./05-knowledge.md) | `modules/knowledge` + `ai-runtime/rag` / `features/knowledge` | `knowledge.{user_settings,bases,documents,ingestion_jobs,parent_chunks}` | 知识库 CRUD、用户 MinerU 凭据管理、文档上传至 MinIO、入库租约与 `q.knowledge.ingest` Worker、50 字 Contextual Retrieval、父子切块、Milvus 稠密+稀疏混合召回 + RRF + Reranker + 页码溯源。 |
| 06 | [`06-voice.md`](./06-voice.md)<br/>（SSOT 见 [`../voice/`](../voice/architecture.md)） | `crates/voice-media/src/rtc/*` + `crates/gateway-server` + `features/conversations/voice` | `identity.voice_profiles` | LiveKit WebRTC 令牌与媒体会话、`voice-media`（`:18201`，`MemoryMax=3G`）Silero VAD v5 + 后台流式 Paraformer + 双信号神经判停（`:18202`，`MemoryMax=1536M`）+ SenseVoiceSmall 精修 + 两阶段打断、可插拔 GPU TTS 网关（`:19880`，`MemoryMax=8G`，`/ws/tts` 双向流，支持 CosyVoice3 BF16 TRT / Qwen3-TTS 双工流 / CosyVoice2）+ 3 个 Edge-TTS 音色、首句问候快路径与并发预热、严格禁 RAG/记忆隔离、双端同构 9 态 FSM。 |
| 07 | [`07-console.md`](./07-console.md) | `modules/console` / `features/console` | `identity.{roles,permissions,role_permissions,user_roles}`、`system.{settings,system_prompts,announcements,mail_accounts,daily_metrics}` | 管理员控制台：用户管理（含 SEC-01 密码查看/重置与踢线）、角色与权限树、系统设置与 API 开关、系统提示词版本与重置、公告、发信邮箱池与连通测试、日维度运行指标看板及 Android `/api/console/*` 兼容。 |
| 08 | [`08-app-updates.md`](./08-app-updates.md) | `modules/app_updates` / Android `core/update` | `system.app_releases` | WireGuard 内网 `:19000` Android 发版 Webhook（HMAC 验签）、最新版本查询、SHA-256 校验元数据与 SSE 更新事件推送。 |
| 09 | [`09-infra-and-reliability.md`](./09-infra-and-reliability.md) | `infra/*` + `ai-runtime/adapters` + `Makefile` / `shared/` | `system.schema_migrations`、`infra.{outbox_events,consumed_events}` | PostgreSQL Wire v3 持久化、Redis Streams 与限流、RabbitMQ + Transactional Outbox + 消费幂等 + DLQ、MinIO、Milvus、SMTP 邮件池、出站 SSRF 防护、健康探针与本地原生门禁。 |

---

## 2. 模块依赖顺序（自底向上）

严格遵循单向无环依赖（DAG），任何上层模块不得绕过下层 Service 直接写表，且 `06-voice` 与 `05-knowledge` / `memory` 完全隔离：

```text
Layer 0（底座）   : 09-infra-and-reliability
                        │
Layer 1（身份）   : 01-auth
                        ├──► 08-app-updates（独立轻量域，仅依赖 09）
                        ├──► 02-models（依赖 09, 01）
                        └──► 03-conversations（依赖 09, 01）
                                │
Layer 2（能力域） : 05-knowledge（依赖 09, 01, 02）
                    06-voice（依赖 09, 01, 02；严禁依赖 05 与 memory）
                                │
Layer 3（编排/管理）: 04-runs（依赖 09, 01, 02, 03, 05）
                     07-console（依赖 09, 01，并只读汇聚 02/03/04/05/08 指标）
```

---

## 3. 当前完成度矩阵（核实基线：2026-12-13）

> 图标说明：`已完成` = 真实生产路径已跑通；`部分完成` = 核心逻辑或库已实现，但存在内存 Stub、大文件未拆分或接口缺口；`待实现` = 仅占位路由或尚未接入主链路。

| 模块 | PG 持久化 | HTTP / SSE 路由 | 核心引擎 / Worker | Web 前端对齐 | Android 路径兼容 | 主要待补齐缺口 |
| :--- | :---: | :---: | :---: | :---: | :---: | :--- |
| **01-auth** | 部分完成 | 部分完成 | 部分完成 | 已完成 | 部分完成 | `sessions`/`refresh_tokens` 仍为内存存储，缺 `POST /api/auth/refresh`、真实 SMTP 验证码投递与 RBAC 细粒度权限落库。 |
| **02-models** | 已完成 | 已完成 | 部分完成 | 部分完成 | 已完成 | 平台/模型/职责绑定已接通 PG 与 SEC-02；待补齐百炼同步（`import-bailian`）、免费额度扣减、`reference_guard` 与前端 `features/models` 独立化。 |
| **03-conversations** | 已完成 | 部分完成 | 已完成 | 已完成 | 部分完成 | 线程与消息已接通 PG；待补齐 Android `/api/chat-thread/rename`、`/api/chat-thread/state` 与自动标题生成。 |
| **04-runs** | 部分完成 | 部分完成 | 部分完成 | 部分完成 | 待实现 | `ai-runtime` 已有 `AgentLoop`、合规与记忆 Worker 库，但尚未全量挂载到 `gateway-server` 的 PG 与 RabbitMQ；缺 Android `/api/chat/{stream,resume,events}` 与完整 HITL 持久化。 |
| **05-knowledge** | 待实现 | 待实现 | 部分完成 | 部分完成 | 待实现 | `ai-runtime/rag.rs` 与 `workers.rs` 已实现纯 Rust 混合 RAG 管线，但 `gateway-server` 路由目前为空 JSON Stub，需全量接通 PG + MinIO + Milvus + MQ。 |
| **06-voice** | 已完成 | 已完成 | 已完成 | 已完成 | 已完成 | 已完成 Batch 1-3 重构：`voice-media`（`:18201`，`src/rtc/*` + `SignalingBus`）、`agent-turn-detector`（`:18202`）、CosyVoice2 `/ws/tts`（`:19880`）、`/api/chat/voice-{prepare,commit}`、双端 9 态 FSM + `VoiceTurnGate` 全链路闭环；详见 [`docs/voice/`](../voice/architecture.md)。 |
| **07-console** | 待实现 | 部分完成 | 部分完成 | 部分完成 | 待实现 | 当前 `console.rs` 为内存存储且仅覆盖部分 `/api/admin/*`；需全量迁入 PG、补齐提示词/邮箱池/API 开关/日指标与 Android `/api/console/*` 兼容路径。 |
| **08-app-updates** | 待实现 | 部分完成 | 已完成 | — | 部分完成 | Webhook 验签、`/latest` 双路径与 Streams 广播已完成，但底层 `InMemoryReleaseStore` 需切换为 `system.app_releases` PG 仓储，并补齐 `/api/app/android-release/events` SSE 别名。 |
| **09-infra-and-reliability** | 部分完成 | 已完成 | 部分完成 | 已完成 | 已完成 | `pg.rs`、RESP2 Redis Streams、MinIO/Milvus HTTP 适配器与原生校验门禁已就绪；待落地 `infra.outbox_events`/`infra.consumed_events` 的 PG 实现、真实 AMQP RabbitMQ 客户端、SMTP 邮箱池与 `outbound_guard.rs` SSRF 防护。 |

---

## 4. 分阶段实现建议

### 阶段一（P0 · 地基解耦与认证/会话收口）
1. **先拆后增**：按 `architecture-design.md` 第 3.3 节拆分 `gateway-server/src/http.rs`（2,076 行）与 `pg_stores.rs`（1,313 行），建立 `http/`、`infra/`、`modules/` 边界，避免后续开发继续堆积单文件。
2. **补齐 `09-infra-and-reliability` 关键底座**：落地 `outbound_guard.rs`（SSRF 防护）、`infra.outbox_events` / `infra.consumed_events` 的 PG 仓储以及真实 RabbitMQ 投递/消费通道。
3. **收口 `01-auth`、`03-conversations`、`08-app-updates`**：完成 `sessions` / `refresh_tokens` / `app_releases` 落库，补齐 `/api/auth/refresh`、Android `/api/chat-thread/{rename,state}` 与 `/api/app/android-release/events`。

### 阶段二（P1 · 模型与对话执行闭环）
1. **收口 `02-models`**：补齐百炼目录同步、额度计数与 `reference_guard`；前端将模型配置从 `features/console/` 独立至 `features/models/`。
2. **打通 `04-runs`**：将 `ai-runtime` 的 `AgentLoop`、工具调用、HITL 审批与 `q.chat.compliance` / `q.memory.extract` Worker 挂载至 `gateway-server` 生产链路，统一 Web 与 Android 的流式对话和异步合规推送。

### 阶段三（P2 · 混合 RAG 知识库与管理后台）
1. **打通 `05-knowledge`**：移除 `http.rs` 中的空数组 Stub，完整接通 `knowledge.*` 5 张 PG 表、MinIO 文档存储、`q.knowledge.ingest` 租约入库、Milvus 混合召回与 Web/Android 全量接口。
2. **打通 `07-console`**：将 `console` 迁移至 PG 持久化，补齐 7 个管理子功能、SMTP 发信池及 Android `/api/console/*` 路由映射。

### 阶段四（P3 · 实时语音全链路与收尾治理）
1. **打通 `06-voice`**：联调 `gateway-server` ↔ `voice-media`（`:18201`）↔ LiveKit（`:7880`）↔ CosyVoice2-0.5B（`:19880`），完成 `identity.voice_profiles` 声纹复刻、试听与端侧 ASR 模型下载接口。
2. **契约与前端对齐**：补齐 Web `features/diagnostics/` 诊断抽屉，清理 `contracts/proto/` 中残留的版本路径前缀与 `docs/deploy-contract.md` 中过时的 Python 描述，全程以 `make verify`（原生 `protoc` / `cargo test` / `tsc` + `eslint` + `vitest`）作为每次合入的硬门禁。
