# 09 · 基础设施与可靠性模块设计文档

> **文档状态**：生产落地版（2026-12-17）  
> **对照依据**：数据库基线 `deploy/migrations/001_schema.sql`、部署契约 `docs/deploy-contract.md`、`deploy/docker-compose.yml`、现役 Rust 实现（`crates/gateway-server/src/{infra/*,core/*,server/*,lib.rs}`）

---

## 1. 模块定位与边界

### 1.1 核心职责
基础设施与可靠性模块为整个四成员 Rust Cargo Workspace（`gateway-server`、`ai-runtime`、`voice-media`、`pstn-bridge`）提供统一、高可靠、可观测的底层底座：
1. **PostgreSQL 16 连接池与迁移治理**：维护长连接复用池（`deadpool-postgres` + `prepare_cached`）、参数化查询、幂等版本化 Schema 迁移（`system.schema_migrations`）、启动期 7 Schema 表结构自检及 `LISTEN/NOTIFY` 实时唤醒循环。
2. **Redis 7 统一事件流、缓存与限流**：提供双连接池（短超时缓存/限流池 + 无读超时阻塞流池）、统一 Redis Streams（`Last-Event-ID` 断线续传）、Cache-Aside 热缓存封装、ZSET 滑动窗口限流与 HTTP `Idempotency-Key` 幂等防重。
3. **RabbitMQ + Transactional Outbox 可靠事件总线**：通过三阶段 Outbox 中继（租约认领 → 无事务带超时发布 + 断连短路 → 批量回写）、发布/消费独立连接 + Publisher Confirms、`infra.consumed_events` 租约幂等消费、6 条业务队列、三级阶梯延迟重试（`10s → 60s → 300s`）与 `q.dead_letter` 死信队列兜底，保障跨库（PG ↔ Milvus ↔ MinIO）最终一致性与重型异步作业解耦。
4. **可观测健康探针与优雅停机**：按 `docs/deploy-contract.md` 契约提供 `/health`（无外部 I/O）与 `/health/ready`（并发 3 秒超时实测 5 大依赖；关闭 `knowledge_entry` 时跳过 Milvus 强检），并在收到 `SIGTERM`/`SIGINT` 后主动关闭长连接 SSE、在 `HTTP_GRACEFUL_DRAIN_SECS=6s` 内排空在途请求并等待 RabbitMQ 消费者排空（上限 `10s`）后 `0` 退出。
5. **Host Caddy 反向代理路由契约**：定义公网 TLS 终结与上游分流边界（Web 静态产物、`gateway-server` HTTP/SSE、LiveKit WebRTC 信令）。
6. **规划中维护能力（尚未启用后台定时 GC）**：按零轮询契约保留未来按需垃圾清理的扩展位（`PeriodicMaintenanceRunner` / `GarbageCollector`），当前版本未启动周期性轮询清理线程。

### 1.2 不做什么（边界声明）
- **严禁反向依赖任何业务模块**：本模块位于最底层 `infra` 层，禁止导入 `auth`/`conversations`/`console`/`knowledge` 等业务领域逻辑；业务消费者处理器（如知识库入库、合规审核、长期记忆提炼）均通过 trait 或回调注入。
- **不存储真实密钥或内网拓扑**：所有中间件凭据仅通过环境变量注入；服务器内网 IP、WireGuard 路由、私钥及宿主机运维脚本均由独立私有运维仓库维护，绝不写入本业务仓库。

### 1.3 对外提供的 Rust Trait / Service 接口与跨模块依赖

| 组件 | 当前实现位置 | 核心能力 / 目标演进 |
| :--- | :--- | :--- |
| `PgPool` | `infra/pg/` | 异步连接池复用、参数化查询、启动期 7 Schema 表结构自检与 `LISTEN infra_outbox_ready` 实时唤醒 |
| `RedisPool` & `EventStreamHub` | `infra/redis_pool/` & `infra/streams.rs` | 连接池复用、会话状态缓存、滑动窗口限流、`Idempotency-Key` 防重与 `XREAD BLOCK` 长阻塞 SSE 扇出 |
| `PgOutboxStore` & `OutboxRelay` | `infra/pg_outbox.rs` & `infra/rabbitmq_worker/outbox_relay.rs` | `FOR UPDATE SKIP LOCKED` 三阶段中继 + `LISTEN infra_outbox_ready` 唤醒 + `lapin` AMQP 0-9-1 发布 |
| `PgConsumedEventStore` & MQ Workers | `infra/mq.rs` & `infra/rabbitmq_worker/{mod,consumers,ingest,pstn_recording}.rs` | 生产 AMQP 0-9-1 消费者（6 条业务队列：`q.resource.cleanup`、`q.knowledge.ingest`、`q.chat.compliance`、`q.memory.extract`、`q.mail.send`、`q.pstn.recording`）、三级阶梯延迟重试与 `q.dead_letter` |
| `MilvusClient` / `MinioClient` | `infra/milvus_v2.rs` & `infra/minio_s3.rs` | AWS SigV4 签名 MinIO 客户端（支持流式读写与前缀批量删除）与 Milvus v2 混合检索/标量过滤删除客户端 |
| `HttpDependencyProbe` | `infra/health_probe.rs` | 并发实测 PostgreSQL、Redis、MinIO、Milvus、RabbitMQ（单项 3s 超时，遵循零定时轮询契约） |
| `PeriodicMaintenanceRunner` & `GarbageCollector` | 目标新增 `infra/{maintenance,gc}.rs` | 定时隔离执行语音/MinIO/PG 垃圾清理与每日指标刷盘 |

---

## 2. 生产实现基线（已全量落地）

以下基础设施能力均已在 `crates/gateway-server/src/infra/` 与 `server/` 中完整落地：

| 子域 | 生产实现位置 | 关键架构与可靠性保障 |
| :--- | :--- | :--- |
| **PG 16 连接池与启动自检** | `infra/pg/{mod,tests}.rs` & `infra/pg_checkpoint.rs` | 长连接池复用、参数化查询、启动期 7 Schema 38 表校验与 `LISTEN infra_outbox_ready` 监听 |
| **Redis 7 连接池、限流与幂等** | `infra/redis_pool/{mod,session_cache}.rs` & `infra/streams.rs` | 统一承载 Redis Streams（`Last-Event-ID` 断线续传）、滑动窗口限流、验证码冷却与 `Idempotency-Key` 防重 |
| **RabbitMQ Outbox 三阶段中继** | `infra/pg_outbox.rs` & `infra/rabbitmq_worker/outbox_relay.rs` | `FOR UPDATE SKIP LOCKED` 认领 `pending`/过期租约 `processing` → `lapin` Publisher Confirms 发布 → 批量回写与指数退避 |
| **RabbitMQ 拓扑与幂等消费** | `infra/mq.rs` & `infra/rabbitmq_worker/{mod,consumers,ingest,pstn_recording}.rs` | 自动声明 `agent.events`/`agent.retry`/`agent.dlx` 3 交换机与 6 条业务队列（含 `q.mail.send`、`q.pstn.recording`）、`q.retry.{10s,60s,300s}` 三级延迟重试、`q.dead_letter` 死信队列及 `infra.consumed_events` 租约幂等 |
| **AWS SigV4 MinIO 与 Milvus v2** | `infra/minio_s3.rs` & `infra/milvus_v2.rs` | 支持流式对象读写、按前缀批量清理断点，以及 Milvus v2 混合向量检索与按标量条件清理 |
| **并发健康探针与优雅停机** | `infra/health_probe.rs` & `server/http_server/mod.rs` | `/health` 零 I/O 秒回、`/health/ready` 并发 3s 超时按需探测；监听 `SIGTERM`/`SIGINT` 主动关闭长连接 SSE 并执行 `HTTP_GRACEFUL_DRAIN_SECS=6s` 在途请求优雅排空 + RabbitMQ 10s 排空 |

## 3. 数据模型与存储映射

### 3.1 PostgreSQL 基础设施表（`deploy/migrations/001_schema.sql`）

1. **`infra.outbox_events`**（事务发件箱表）
   - 列：`id uuid PK`、`event_key text UNIQUE`、`routing_key text`、`payload jsonb`、`status text CHECK ('pending' | 'processing' | 'published' | 'failed')`、`attempts integer DEFAULT 0`、`last_error text`、`available_at timestamptz DEFAULT now()`、`locked_until timestamptz`、`published_at timestamptz`、`created_at timestamptz`。
   - 部分索引：
     - `idx_outbox_pending (available_at) WHERE status = 'pending'`
     - `idx_outbox_processing_lease (locked_until) WHERE status = 'processing'`
     - `idx_outbox_published_at (published_at) WHERE status = 'published'`
2. **`infra.consumed_events`**（消费幂等与崩溃接管表）
   - 列：`consumer text`、`event_key text`、`status text DEFAULT 'completed' CHECK ('processing' | 'completed')`、`lease_until timestamptz`、`processed_at timestamptz DEFAULT now()`。
   - 联合主键：`pk_consumed_events (consumer, event_key)`；清理索引：`idx_consumed_processed_at (processed_at)`。
3. **`system.schema_migrations`**（迁移账本表）
   - 列：`version varchar(120) PK`、`checksum varchar(64)`、`applied_at timestamptz DEFAULT now()`。

### 3.2 RabbitMQ 拓扑契约

| 类型 | 名称 | 参数 / 绑定规则 | 并发 / 用途 |
| :--- | :--- | :--- | :--- |
| Exchange（Topic） | `agent.events` | `durable=true` | 主业务事件交换机 |
| Exchange（Direct） | `agent.retry` | `durable=true` | 阶梯延迟重试路由交换机 |
| Exchange（Direct） | `agent.dlx` | `durable=true` | 耗尽重试后的死信交换机 |
| Queue（业务） | `q.resource.cleanup` | 绑定 `agent.events`（`q.resource.cleanup` + 重试回流键） | 异步清理 Milvus 向量与 MinIO 对象/前缀 |
| Queue（业务） | `q.knowledge.ingest` | 绑定 `agent.events`（`q.knowledge.ingest` + 重试回流键） | 文档解析与向量化重任务 |
| Queue（业务） | `q.chat.compliance` | 绑定 `agent.events`（`q.chat.compliance` + 重试回流键） | 对话合规异步审核 |
| Queue（业务） | `q.memory.extract` | 绑定 `agent.events`（`q.memory.extract` + 重试回流键） | 文字聊天长期记忆提炼 |
| Queue（业务） | `q.mail.send` | 绑定 `agent.events`（`q.mail.send` + 重试回流键） | 注册验证码与异步邮件池发送 |
| Queue（业务） | `q.pstn.recording` | 绑定 `agent.events`（`q.pstn.recording` + 重试回流键） | PSTN 接通后单声道 WAV → M4A 转码与 MinIO 归档 |
| Queue（重试） | `q.retry.10s` / `q.retry.60s` / `q.retry.300s` | 绑定 `agent.retry`（`retry.{10s,60s,300s}` 与 `retry.{10s,60s,300s}.<queue>`），`x-message-ttl={10000,60000,300000}`，`x-dead-letter-exchange=agent.events` | 三级阶梯延迟重试，TTL 到期自动回流原业务队列 |
| Queue（死信） | `q.dead_letter` | 绑定 `agent.dlx`（`q.dead_letter`、各业务队列名与重试路由键） | 死信持久化队列，供告警巡检与人工/自动化回放 |

### 3.3 Redis、MinIO 与 Milvus 资源命名

- **Redis Streams**：
  - `stream:chat:{conversation_id}`（对话流 `chat_delta` / `chat_done` / `compliance_violation`）
  - `stream:system:updates`（Android 发版 `android_release`）
  - `stream:system:config`（控制台角色/公告/提示词变更 `config_refresh`）
- **Redis 缓存与控制键**：`{prefix}:rbac:*`、`{prefix}:console:*`、`{prefix}:sys:*`、`{prefix}:analytics:*`、`{prefix}:ratelimit:{scope}:{digest}`、`{prefix}:idempotency:{scope}:{actor_id}:{sha256}`、`{prefix}:email_{code,cooldown,attempts}:{purpose}:{sha256}`。
- **MinIO 桶与键规范**（强制 `minio://{bucket}/{object_key}` URI）：
  - `knowledge-documents`：原文 `{user_id}/{kb_id}/{doc_id}{ext}`；解析断点 `_checkpoints/{doc_id}/...`（GC 对非 `processing`/`failed` 文档且超过 24h 的断点自动回收）。
  - `voice-models`（代码默认 `voice-prompts`，按 `MINIO_VOICE_BUCKET` 配置）：私有音色 `{user_id}/{voice_id}.zip`、声纹特征与 PSTN 通话录音 `pstn-recordings/{user_id}/{call_id}.m4a`；`system/*` 前缀受 GC 白名单保护绝不误删。
- **Milvus 集合规范**：按嵌入模型与 `catalog_id` 隔离集合，标量元数据强制包含 `user_id`、`kb_id`、`doc_id`、`parent_id`，支持 Dense + 中文 BM25 混合检索与按表达式异步清理。

### 3.4 本地与生产中间件端口绑定契约（`deploy/docker-compose.yml`）
所有容器宿主机端口严格仅绑定 `127.0.0.1` 回环地址，禁止暴露公网：
- PostgreSQL 16：`127.0.0.1:5432`
- Redis 7：`127.0.0.1:6379`（开启 AOF + `requirepass`）
- MinIO：`127.0.0.1:9000`（S3 API）/ `127.0.0.1:9001`（Console）
- Milvus v3.0.0：`127.0.0.1:19530`（gRPC/REST）/ `127.0.0.1:9091`（`/healthz`）
- RabbitMQ 3：`127.0.0.1:5672`（AMQP）/ `127.0.0.1:15672`（Management）
- LiveKit SFU：`127.0.0.1:7880`（HTTP/WS）/ `7881`（TCP）/ `50000-50100/udp`（WebRTC 媒体）
- `gateway-server`：`127.0.0.1:18000`（`MemoryMax=1536M`）
- `voice-media`：`127.0.0.1:18201`（`MemoryMax=3G`）
- `pstn-bridge`：`127.0.0.1:18203`（`MemoryMax=256M`，BlueZ HFP-HF / WebRTC APM / 接通后录音）
- `agent-turn-detector.service`：`127.0.0.1:18202`（`MemoryMax=1536M`，Smart Turn v3.2 + LiveKit turn-detector v0.4.1-intl）
- `cosyvoice-tts.service`：`127.0.0.1:19880`（`MemoryMax=8G`，默认 Qwen3-TTS 原生双工流，支持热切 CosyVoice3 / CosyVoice2，`/ws/tts` 双向流 + `/tts` 试听/预热）

---

## 4. Web & Android 统一接口契约

### 4.1 健康与就绪探针（遵循 `docs/deploy-contract.md`）

| 端点 | 鉴权 | 语义与响应契约 |
| :--- | :--- | :--- |
| `GET /health` | 免鉴权 | 轻量存活探针，**零外部 I/O**。固定返回 `200`：`{"status":"ok","git_sha":"<APP_GIT_SHA\|null>","deployed_at":"<ISO8601\|null>"}`。 |
| `GET /health/ready` | 免鉴权 | 全量依赖就绪探针，**并发实测** PostgreSQL、Redis、MinIO、Milvus、RabbitMQ（单项 3s 超时）。全部正常返回 `200`（`status="ok"`），任一失败返回 `503`（`status="degraded"`）并在 `checks` 中返回具体故障项。 |

### 4.2 统一 SSE 断线续传与幂等头契约
- **SSE 订阅**：`GET /api/streams/{topic}`（`topic` 取 `updates` / `config` / `{conversation_id}`），支持标准 `Last-Event-ID: <ms>-<seq>` 请求头精准补发断点之后帧；非法 ID 返回 `400 INVALID_LAST_EVENT_ID`。
- **HTTP 写接口幂等头**：关键创建接口支持可选 `Idempotency-Key`（截断上限 128 字符）；并发重入返回 `409 IDEMPOTENCY_IN_PROGRESS`，已完成 5 分钟内重放直接返回首次结果，Redis 不可达时降级放行不阻塞写业务。

### 4.3 运维侧 DLQ 检视与回放契约（目标扩展）
- `GET /api/console/infra/dlq`（权限 `system:settings:write`）：查看 `q.dead_letter` 堆积条数与前 N 条死信元数据（`event_key`、`x-original-routing-key`、`x-retry-count`、脱敏 `payload` 摘要）。
- `POST /api/console/infra/dlq/replay`（权限 `system:settings:write`）：按 `event_keys` 或 `limit` 将 `q.dead_letter` 消息剥离旧 `cc`/`bcc`/`x-death` 头、重置 `x-retry-count=0` 后重新发布至 `agent.events`（路由键取 `x-original-routing-key`）。

### 4.4 Host Caddy `:443` 反向代理路由契约

| 公网路径匹配 | 上游目标 | 代理与流式传输契约 |
| :--- | :--- | :--- |
| `/health`、`/health/ready` | `127.0.0.1:18000`（`gateway-server`） | 直接透传，用于公网发布门禁与探活验收 |
| `/api/conversations/*/messages:stream`、`/api/streams/*` | `127.0.0.1:18000`（`gateway-server`） | **强制禁用响应缓冲**（Caddy `flush_interval -1`），透传 `Last-Event-ID` 与 `X-Client-Pubkey` |
| `/api/*` | `127.0.0.1:18000`（`gateway-server`） | 透传 `Authorization`、`X-Client-Pubkey`、`Idempotency-Key`、`X-Webhook-Signature-256`、`X-Webhook-Timestamp`、`X-Webhook-Secret`、`X-Forwarded-For` |
| `/livekit/*` | `127.0.0.1:7880`（LiveKit SFU） | 透传 WebSocket Upgrade 握手头，保持长连接（配合宿主机 `7881` TCP 与 `50000-50100/udp` 媒体端口） |
| 其余路径 `/*` | 前端静态产物目录 `frontend/dist` | SPA `try_files {path} /index.html`；`index.html` 设 `Cache-Control: no-cache`（确保 `<meta name="app-git-sha">` 原子生效），带哈希静态资源设长缓存 |

---

## 5. 关键流程、状态机与边界红线

### 5.1 现役 Rust 代码文件落点（`crates/gateway-server/src/infra/`）

- `mod.rs`：基础设施聚合装配与后台任务生命周期管理。
- `pg/{mod,tests}.rs`、`pg_outbox.rs`、`pg_checkpoint.rs`：PostgreSQL 连接池、Outbox 持久化与状态图检查点存储。
- `redis_pool/{mod,session_cache}.rs`、`streams.rs`：Redis 连接池、会话缓存与 Redis Streams SSE 扇出。
- `mq.rs`、`rabbitmq_worker/{mod,outbox_relay,consumers,ingest,pstn_recording}.rs`：`lapin` AMQP 0-9-1 独立连接 Broker、拓扑声明与 6 类后台消费者（资源清理、知识库入库、对话合规、记忆提炼、注册邮件发送、PSTN 录音转码归档）。
- `minio_s3.rs`、`milvus_v2.rs`、`llm.rs`、`smtp.rs`、`ssrf.rs`、`internal_http.rs`、`health_probe.rs`：对象存储、向量库、上游推理、SMTP 邮箱池、SSRF 防护与并发依赖探针。

### 5.2 Outbox 三阶段中继状态机与租约回收
```text
[业务事务写入] --> pending (available_at=now)
                      │
                      │ Phase 1: 短事务 SELECT ... FOR UPDATE SKIP LOCKED (batch=32)
                      │          设置 status='processing', locked_until=now+60s
                      ▼
                 processing ──(Worker 崩溃/OOM 且 locked_until <= now)──► 被其他 Worker 重新认领
                      │
                      │ Phase 2: 无 DB 事务逐条发布（单条超时 10s）
                      ├─ 成功 ───────────────────────────────► Phase 3: status='published', published_at=now, locked_until=NULL
                      ├─ 单条拒绝 / 超时（attempts < 10）────► Phase 3: status='pending', attempts+1, available_at=now+min(2^n, 300s)
                      ├─ 重试耗尽（attempts >= 10）──────────► Phase 3: status='failed', locked_until=NULL（告警）
                      └─ Broker 连接级异常（短路）───────────► 失败条记重试；本批剩余未发条目立即 ReleaseLease 回 pending（不增 attempts）
```

### 5.3 `infra.consumed_events` 幂等消费与崩溃接管状态机
1. **原子抢占**：`INSERT INTO infra.consumed_events (consumer, event_key, status, lease_until) VALUES (..., 'processing', now+300s) ON CONFLICT (consumer, event_key) DO UPDATE SET lease_until=now+300s WHERE status='processing' AND lease_until <= now RETURNING event_key`。
2. **结果分支**：
   - 未返回行：说明已 `completed` 或另一存活消费者正在租约期内处理，直接跳过并 ACK；
   - 返回行：释放 DB 连接，无锁执行业务 Handler：
     - **执行成功**：短事务更新为 `status='completed', lease_until=NULL`，随后向 RabbitMQ 发送 ACK；
     - **执行异常**：删除 `status='processing'` 占位行并向上抛错，由 Broker 按 `select_retry_routing_key(retry_count, max_retries=3)` 转发至 `q.retry.{10s,60s,300s}` 或 `q.dead_letter`；
     - **进程中途 SIGKILL/OOM**：占位行留在 `processing`，300s 租约到期后由重投消息合法接管，彻底消除永久丢消息黑洞。

### 5.4 故障隔离与可靠性红线
- **连接池与长事务隔离**：严禁在持有 PostgreSQL 事务期间执行 RabbitMQ 发布、Milvus/MinIO 网络 I/O 或 LLM 流式调用；所有外部 I/O 必须在事务提交或释放连接后执行。
- **MinIO GC 24 小时宽限期红线**：孤儿对象扫描必须校验 `last_modified < now - 24h`，绝不误删正在分片上传或尚未提交 DB 事务的新文件；`voice-models/system/*` 永久豁免清理。
- **PG 历史大表分批删除红线**：`infra.outbox_events`（14 天已发布）与 `infra.consumed_events`（14 天已完成）必须按 `LIMIT 1000` 循环短事务分批删除，严禁单条大 `DELETE` 锁表或引发 WAL 暴涨。
- **优雅停机红线**：收到 `SIGTERM` 后，Axum HTTP 服务停止接收新连接，经共享 `watch` 通道立即终止长连接 SSE（`http_server/sse.rs`）并在 `HTTP_GRACEFUL_DRAIN_SECS=6s` 内排空在途请求；RabbitMQ 消费者取消订阅并在最多 `10s` 内排空 ACK 后以状态码 `0` 退出。

---

## 6. 验收标准与测试矩阵

| 层级 | 测试用例 / 场景 | 预期结果 |
| :--- | :--- | :--- |
| **单元测试（Rust）** | `OutboxRelay` 三阶段 + 连接级短路：3 条待发消息，第 2 条触发 `BrokerError::Connection` | 第 1 条变 `published`；第 2 条 `attempts=1` 回 `pending`；第 3 条未触达 Broker、`attempts=0` 释放租约回 `pending` |
| **单元测试（Rust）** | `OutboxRelay` 租约过期回收：`status='processing'` 且 `locked_until <= now` | 下一次 `claim_lease` 成功接管并发布 |
| **单元测试（Rust）** | RabbitMQ 重试路由与头清洗：`retry_count=0/1/2/3`；原始头含 `cc`/`bcc`/`x-death` | 依次路由至 `retry.10s`、`retry.60s`、`retry.300s`、`agent.dlx / q.dead_letter`；转发头自动剥离旧路由与死亡头 |
| **单元测试（Rust）** | `ResourceCleanupConsumer` 部分失败幂等：Milvus 成功但 MinIO 超时 | 不写入 `completed`；MinIO 恢复重试后仅清理剩余对象并标记 `completed`；再次重复投递返回 `DuplicateSkipped`（零外部调用） |
| **集成测试（PG + RabbitMQ）** | `PgConsumedEventStore` 模拟消费者崩溃（留存过期 `processing` 行）后重投 | 租约到期后新消费者成功抢占并完成业务，更新为 `completed` |
| **集成测试（GC + Maintenance）** | 造入超期 25h MinIO 孤儿文件、1h 新上传文件、35 天 `run_attempts`、15 天 `outbox_events`（2500 条），运行 `PeriodicMaintenanceRunner::run_once` | 仅删除 25h 孤儿与超期历史（分 3 批删完 2500 条 Outbox）；1h 新文件与 `system/*` 音色完好无损；单任务注入异常不中断其余任务 |
| **故障注入与 E2E 验收** | 1. 停止 Milvus 后请求 `GET /health/ready`；<br>2. 向运行中 `gateway-server` 发送 `SIGTERM`；<br>3. 经 Host Caddy 验证 SSE 实时首帧与 `Last-Event-ID` 续传 | 1. 3s 内返回 `503` 且 `checks.milvus` 标红、其余 `ok`；<br>2. 5s 内完成在途请求收尾并退出码 0；<br>3. Caddy 无缓冲实时推帧，断线重连零丢帧 |
