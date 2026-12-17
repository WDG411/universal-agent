# agent-react 模块设计文档导航与架构全景

> **文档日期**：2026-12-17  
> **配套总纲**：[`../architecture-design.md`](../architecture-design.md)  
> **语音与 PSTN 专题**：[`../voice/architecture.md`](../voice/architecture.md) · [`../voice/pstn-design.md`](../voice/pstn-design.md)  
> **数据权威**：[`../../deploy/migrations/001_schema.sql`](../../deploy/migrations/001_schema.sql)（7 Schema / 38 表）

---

## 1. 模块文档导航表（9 份）

本目录按领域垂直切分（8 个业务模块 + 1 个基础设施与可靠性模块），与 [`../architecture-design.md`](../architecture-design.md) 中的 Rust 目录树及 PostgreSQL 所有权矩阵一一对应：

| 序号 | 模块文档 | 对应代码域（后端 / 前端） | 独占写入数据表（PG Owner） | 核心职责范围 |
| :-: | :--- | :--- | :--- | :--- |
| 01 | [`01-auth.md`](./01-auth.md) | `domains/auth` / `features/auth` | `identity.{users,sessions,refresh_tokens}`（注册时赋 `user_roles` 默认角色） | 邮箱验证码注册/登录、HS256 JWT、可撤销会话与 Refresh Token 单次轮换、RBAC 鉴权中间件、SEC-01/SEC-02 基础安全约束。 |
| 02 | [`02-models.md`](./02-models.md) | `domains/models` / `features/models` | `model_catalog.{platforms,models,role_bindings,revision}` | 用户自带平台与 API Key（SEC-01 落库 / SEC-02 传输）、模型参数配置、职责绑定、免费额度追踪、百炼目录同步、连接测试与引用守卫（`reference_guard`）。 |
| 03 | [`03-conversations.md`](./03-conversations.md) | `domains/chat` / `features/conversations`（会话侧栏与消息列表） | `conversation.threads`（协同清理 `conversation.messages`） | 会话线程 CRUD、置顶、重命名、自动标题、明文历史消息分页查询，以及 Android `/api/chat-thread/*` 兼容接口。 |
| 04 | [`04-runs-and-memory.md`](./04-runs-and-memory.md) | `domains/chat` + `ai-runtime/{graph,context}` + `infra/rabbitmq_worker` / `features/conversations` + `features/diagnostics` | `conversation.{run_attempts,messages,tool_calls,hitl_requests}`、`memory.{entries,extraction_jobs}` | 轻量无锁 `AgentLoop`、流式 SSE 对话与 `Last-Event-ID` 续传、工具调用、HITL 审批/参数编辑/用户输入恢复、异步合规审核（放行 0 写库，违规 CAS）与长期记忆提炼/召回。 |
| 05 | [`05-knowledge.md`](./05-knowledge.md) | `domains/knowledge` + `infra/{milvus_v2,minio_s3,rabbitmq_worker}` / `features/knowledge` | `knowledge.{user_settings,bases,documents,ingestion_jobs,parent_chunks}` | 知识库 CRUD、用户 MinerU 凭据管理、文档上传至 MinIO、入库租约与 `q.knowledge.ingest` Worker、50 字 Contextual Retrieval、父子切块、Milvus 稠密+稀疏混合召回 + RRF + Reranker + 页码溯源。 |
| 06 | [`06-voice.md`](./06-voice.md)<br/>（SSOT 见 [`../voice/`](../voice/architecture.md)） | `crates/voice-media` + `crates/pstn-bridge` + `domains/{voice,pstn}` / `features/conversations` | `identity.{voice_profiles,user_pstn_personas,pstn_contacts,pstn_call_templates}`、`conversation.{pstn_calls,pstn_call_events}` | LiveKit WebRTC 令牌与媒体会话、`voice-media`（`:18201`，`MemoryMax=3G`）Silero VAD v5 + 后台流式 Paraformer + 双信号神经判停（`:18202`，`MemoryMax=1536M`）+ SenseVoiceSmall 精修 + 两阶段打断、本地 GPU 多引擎 TTS 网关（`:19880`，`MemoryMax=8G`，默认 Qwen3-TTS 双工流，支持热切 CosyVoice3 / CosyVoice2，3 个本地克隆音色）+ 3 个 Edge-TTS 音色、首句问候快路径与并发预热、双端同构 9 态 FSM，以及 `pstn-bridge`（`:18203`）代打电话三方房间闭环。 |
| 07 | [`07-console.md`](./07-console.md) | `domains/console` / `features/console` | `identity.{roles,permissions,role_permissions,user_roles}`、`system.{settings,system_prompts,announcements,mail_accounts,daily_metrics}` | 管理员控制台：用户管理（含 SEC-01 密码查看/重置与踢线）、角色与权限树、系统受控接口开关（含知识库入口联动 Milvus 启停）、系统提示词版本与重置、公告、发信邮箱池与连通测试、本地 TTS 引擎切换与启停、日维度运行指标看板及 Android `/api/console/*` 兼容。 |
| 08 | [`08-app-updates.md`](./08-app-updates.md) | `domains/updates` / Android `core/update` | `system.app_releases` | Cloudflare Worker 转发 Android 发版 Webhook（`X-Webhook-Secret` / HMAC 验签）、最新版本查询、SHA-256 校验元数据与 SSE 更新事件推送。 |
| 09 | [`09-infra-and-reliability.md`](./09-infra-and-reliability.md) | `infra/*` + `core/*` + `server/*` + `Makefile` / `shared/` | `system.schema_migrations`、`infra.{outbox_events,consumed_events}` | PostgreSQL 持久化与连接池、Redis Streams 与限流、RabbitMQ `lapin` 消费 + Transactional Outbox + 消费幂等 + DLQ、MinIO SigV4、Milvus v2、SMTP 邮件池、出站 SSRF 防护、健康探针与本地原生门禁。 |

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
Layer 3（编排/管理）: 04-runs-and-memory（依赖 09, 01, 02, 03, 05）
                     07-console（依赖 09, 01，并只读汇聚 02/03/04/05/08 指标）
```

---

## 3. 全栈模块落地状态矩阵（核实基线：2026-12-17）

> 所有业务模块均已完成代码模块化拆分（单文件 `<= 650` 行）并接入真实 PostgreSQL 16、Redis 7、MinIO、Milvus 与 RabbitMQ 生产链路：

| 模块 | PG 持久化 | HTTP / SSE 路由 | 核心引擎 / Worker | Web 前端对齐 | Android 路径兼容 | 生产落地说明 |
| :--- | :---: | :---: | :---: | :---: | :---: | :--- |
| **01-auth** | 已完成 | 已完成 | 已完成 | 已完成 | 已完成 | `identity.{users,sessions,refresh_tokens,user_roles}` 全量落库 PG，接入 Redis 验证码冷却/限流、Refresh Token 轮换与重放吊销、RBAC 细粒度权限矩阵。 |
| **02-models** | 已完成 | 已完成 | 已完成 | 已完成 | 已完成 | 平台/模型/职责绑定全量落库 PG，支持 SEC-01/02 加密、出站 SSRF 防护、百炼目录一键导入、连接测试、免费额度记账与引用守卫。 |
| **03-conversations** | 已完成 | 已完成 | 已完成 | 已完成 | 已完成 | 会话元数据与明文消息游标分页落库 PG，支持置顶不污染 `updated_at`、首轮自动标题、单事务级联清理 + Outbox 通知与 Android `/api/chat-thread/*`。 |
| **04-runs-and-memory** | 已完成 | 已完成 | 已完成 | 已完成 | 已完成 | 真 chunked SSE + `Last-Event-ID` 断线续传、无锁 `AgentLoop`、工具调用、HITL 挂起恢复、异步合规 CAS（`q.chat.compliance`）与长期记忆提炼召回（`q.memory.extract`）。 |
| **05-knowledge** | 已完成 | 已完成 | 已完成 | 已完成 | 已完成 | 全量接通 `knowledge.*` 5 张 PG 表、MinIO SigV4 上传与断点恢复、Milvus 稠密+稀疏混合检索 + RRF + Reranker、`q.knowledge.ingest` 租约入库与 SSE 进度流。 |
| **06-voice** | 已完成 | 已完成 | 已完成 | 已完成 | 已完成 | `voice-media`（`:18201`）+ `pstn-bridge`（`:18203`）+ `agent-turn-detector`（`:18202`）+ 多引擎 GPU TTS 网关（`:19880`，默认 Qwen3-TTS，支持热切 CosyVoice3 / CosyVoice2，3 本地克隆音色 + 3 Edge-TTS 音色）全链路闭环；详见 [`docs/voice/`](../voice/architecture.md)。 |
| **07-console** | 已完成 | 已完成 | 已完成 | 已完成 | 已完成 | 全量落库 `identity.*` 与 `system.*` 表，支持用户/角色权限、3 项受控接口开关（`auth_register`、`knowledge_entry` 联动 Milvus 启停、`voice_sessions`）、提示词版本管理、公告、SMTP 邮箱池、本地 TTS 引擎切换与数据大屏。 |
| **08-app-updates** | 已完成 | 已完成 | 已完成 | — | 已完成 | `system.app_releases` 幂等 UPSERT 落库 + Redis 最新版本缓存 + `stream:system:updates` 实时推送，支持 `/api/updates/android/*` 与 `/api/app/android-release/*` 双路径。 |
| **09-infra-and-reliability** | 已完成 | 已完成 | 已完成 | 已完成 | 已完成 | `infra/` 分域实现 PG 连接池与 `LISTEN infra_outbox_ready` Outbox Relay、Redis 连接池、MinIO SigV4、Milvus v2、`lapin` RabbitMQ 三级重试消费者、SMTP 邮箱池、SSRF 防护与并发就绪探针。 |
