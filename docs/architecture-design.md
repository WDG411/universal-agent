# agent-react 全栈总架构与文件结构设计文档

> **文档日期**：2026-12-13  
> **适用仓库**：`agent-react`（只读对齐 `repo-android` 客户端与 `ops-repo` Dell G15 生产运维配置）  
> **权威基线**：`Cargo.toml`、`deploy/migrations/001_schema.sql`、`deploy/docker-compose.yml`、`scripts/verify.py`、`ops-repo/nodes/debian/` 及历史提交 `f5a4fd9`

---

## 1. 总体架构目标与设计原则

### 1.1 技术栈与总体定位

`agent-react` 是面向自托管单节点 GPU 生产环境（Dell G15 `debian-g15`，公网域名 `agent.wdg.ccwu.cc`）的全栈 AI 智能体与实时语音通话平台：

- **全 Rust 后端（零 Python 业务运行时）**：后端收口为单一 Cargo Workspace（`Cargo.toml`），编译产出 **2 个独立常驻二进制**（`gateway-server`、`voice-media`）并共享 **1 个核心推理与后台库 Crate**（`ai-runtime`）。实时语音专题设计详见 [`docs/voice/architecture.md`](./voice/architecture.md)、[`docs/voice/state-machine.md`](./voice/state-machine.md) 与 [`docs/voice/protocol.md`](./voice/protocol.md)。
- **独立语音推理进程**：宿主机独立运行两个本地推理进程，均仅绑定 `127.0.0.1` 且不承载任何业务状态或数据库访问：
  - `cosyvoice-tts.service`（CosyVoice2-0.5B GPU，监听 `127.0.0.1:19880`，`MemoryMax=8G`，`COSYVOICE_TOKEN_HOP_LEN=25`），提供 `/ws/tts` 双向 WebSocket 流式合成与 `/tts` 试听/预热；
  - `agent-turn-detector.service`（CPU ONNX 双信号神经判停，监听 `127.0.0.1:18202`，`MemoryMax=1536M`），融合 Smart Turn v3.2 与 LiveKit turn-detector v0.4.1-intl。
- **React 19 Web 客户端（Host Caddy 直出，无 nginx）**：基于 React 19 + TypeScript + Vite + Tailwind CSS v4 构建，静态产物直接发布至宿主机 `/srv/agent-react-web`，由宿主机 `caddy.service` 直出（传统容器化 nginx `agent-react-web.service` 已退役）。
- **Android 原生客户端**：基于 Kotlin + Jetpack Compose + OkHttp + LiveKit SDK（位于 `repo-android/android/`），与 Web 共享同一套 `gateway-server` HTTP/SSE/WebRTC 控制面契约，并保留历史移动端路径兼容。

### 1.2 核心设计原则（不可违背的工程铁律）

1. **零假模型 / 零假音色 / 零假回复**：
   - 严禁在后端代码、种子数据或前端状态中硬编码虚构模型、假音色或模拟 AI 回复。
   - 用户必须通过模型控制台配置自己的上游平台与 API Key（支持 `ollama`、`dashscope`、`openai`、`deepseek`、`custom`），未配置时显式返回空目录或明确错误提示。
   - 实时语音 TTS（CosyVoice2-0.5B）推理失败时必须显式返回 `Err(TtsError::Unavailable(_))`，严禁静默降级至其他音色或引擎。
2. **用户自带 API Key 与双层安全契约（SEC-01 / SEC-02）**：
   - **SEC-01（落库可逆认证加密）**：用户密码（`identity.users.password_hash` + `password_key_version`）、用户模型平台 API Key（`model_catalog.platforms.api_key_ciphertext`）、用户 MinerU 解析 Token（`knowledge.user_settings.mineru_token_ciphertext`）及系统发信邮箱密码（`system.mail_accounts.password_ciphertext`）均采用服务端主密钥认证加密落库，支持 `key_version` 平滑轮换；其中用户密码的可逆加密满足管理员控制台查看与协助重置的运维需求。
   - **SEC-02（传输层 Fail-Closed 混合信封）**：所有返回敏感凭据的接口强制校验请求头 `X-Client-Pubkey`（DER 长度 `256..=4096` 字节），采用 `RSA-OAEP-2048/SHA-256 + AES-256-GCM` 混合信封格式（`enc:v1:...`）返回；缺失公钥时对应敏感字段严格返回 `null`，非法或弱公钥直接拒绝并返回 `400 INVALID_CLIENT_PUBKEY`。
3. **语音链路默认零 RAG 隔离（运行时/会话可配置）**：
   - 实时语音通话以端到端低延迟为第一目标，`VOICE_RAG_ENABLED` 作为默认关闭（`false`）的运行时/会话级配置（而非编译期写死断言）；默认语音路径保持零 RAG 检索与零工具调用开销（使用零工具集 `EmptyVoiceToolset`），Milvus 与知识库检索默认仅服务于文字聊天与长期记忆。
4. **控制面与媒体面解耦**：
   - `agent-react-gateway.service`（`:18000`）与 `agent-react-voice-media.service`（`:18201`）在 systemd 层面刻意不互相绑定，网关升级或重启不中断在线 LiveKit WebRTC 语音通话。
5. **无锁化会话执行与明文关系存储**：
   - 废除历史 Python LangGraph 框架与全局 `RunGate` 写锁；对话执行采用轻量轮次级 `AgentLoop`（并支持纯 Rust `PgCheckpointStore` 持久化图执行快照至 `checkpoint.checkpoints`），业务历史直接落盘 `conversation.{threads,run_attempts,messages,tool_calls,hitl_requests}` 明文关系表；异步合规审核放行 0 写库，仅违规时通过原子 CAS 更新状态并推送 Redis Streams。
6. **历史 `f5a4fd9` 业务细节继承原则**：
   - 历史基线提交 `f5a4fd9`（共 500 个文件）完整沉淀了业务领域语义与交互细节，包括：`auth`（邮箱验证码冷却、可用性校验、可撤销会话与 Refresh Token 轮换）、`models`（平台连接、百炼目录同步与免费额度追踪、模型引用守卫 `reference_guard`、职责绑定）、`conversations` & `runs`（置顶/自动标题、工具调用卡片、HITL 审批/参数编辑/用户输入三种交互、异步合规拦截卡片、SSE 诊断抽屉）、`knowledge`（MinerU 断点解析、父子切块、文档修复与向量清理、入库租约与 SSE 状态流）、`voice`（LiveKit WebRTC、双阶段柔和打断、声纹克隆与试听）、`console`（用户/角色/权限树、API 开关、系统提示词版本与重置、公告、发信邮箱池与连通测试、日维度运行指标看板）以及 `app_updates`（Android 发版 Webhook 与 SSE 推送）。
   - Rust 重构必须完整继承上述业务语义与数据约束，彻底摒弃历史 Python 运行时、nginx 容器以及无意义的 `v1`/`v2` 命名噪音。

---

## 2. 系统分层与运行时进程拓扑

### 2.1 分层架构与运行时拓扑图（Dell G15 `debian-g15`）

```mermaid
flowchart TB
    subgraph Clients["客户端层"]
        Web["React 19 Web 浏览器<br/>https://agent.wdg.ccwu.cc"]
        Android["Android 客户端<br/>Kotlin / Compose / LiveKit"]
        Relay["VPS-B WireGuard 中继<br/>10.77.44.1 -> 10.77.44.3:19000"]
    end

    subgraph HostSys["Dell G15 宿主机 · systemd (system)"]
        Caddy["caddy.service<br/>:443 HTTPS (Cloudflare DNS-01)<br/>10.77.44.3:19000 内网 Webhook"]
        StaticWeb["静态产物目录<br/>/srv/agent-react-web<br/>(/assets/*, /voice/*, index.html)"]
    end

    subgraph HostUser["Dell G15 宿主机 · systemd (--user)"]
        Gateway["agent-react-gateway.service<br/>Rust gateway-server · 127.0.0.1:18000<br/>HTTP/SSE API · Outbox Relay · MQ Workers"]
        VoiceMedia["agent-react-voice-media.service<br/>Rust voice-media · 127.0.0.1:18201 (MemoryMax=3G)<br/>Silero VAD v5 · Paraformer · SenseVoice · 两阶段打断"]
        TurnDetector["agent-turn-detector.service<br/>双信号神经判停 · 127.0.0.1:18202 (MemoryMax=1536M)<br/>Smart Turn v3.2 + LiveKit turn-detector v0.4.1-intl"]
        LiveKit["agent-react-livekit.service<br/>livekit-server (宿主二进制优先)<br/>127.0.0.1:7880 信令 · 7881 TCP · 50000-50100 UDP"]
        CosyVoice["cosyvoice-tts.service<br/>CosyVoice2-0.5B GPU TTS (MemoryMax=8G)<br/>127.0.0.1:19880 (/health, /tts, WS /ws/tts)"]
        OpsSvcs["运维辅助服务<br/>agent-ops-agent :19101 · deploy-receiver :19100<br/>deploy-worker · cf-ipv6-ddns · agent-pg-backup.timer"]
    end

    subgraph InfraPodman["Podman 容器栈 · agent-react-infra.service (仅绑定 127.0.0.1)"]
        PG["PostgreSQL 16<br/>127.0.0.1:5432<br/>7 Schema / 33 表"]
        Redis["Redis 7 (AOF)<br/>127.0.0.1:6379<br/>Streams / 缓存 / 限流"]
        RabbitMQ["RabbitMQ 3-management<br/>127.0.0.1:5672 (AMQP)<br/>127.0.0.1:15672 (UI)"]
        MinIO["MinIO<br/>127.0.0.1:9000 (S3 API)<br/>127.0.0.1:9001 (Console)"]
        Milvus["Milvus Standalone (v3.0.0)<br/>127.0.0.1:19530 (gRPC)<br/>127.0.0.1:9091 (HTTP/Health)<br/>生产启用 embedEtcd + local storage"]
    end

    subgraph External["外部上游服务（仅用户自带凭据 + 出站 SSRF 防护）"]
        LLM["用户配置 LLM / Embedding / Rerank / ASR<br/>DashScope / OpenAI / DeepSeek / Ollama / Custom"]
        MinerU["MinerU 文档解析服务"]
        SMTP["外部 SMTP 邮件服务器"]
    end

    Web -->|"HTTPS /api/*, /health*"| Caddy
    Web -->|"WSS /livekit/*"| Caddy
    Web -->|"HTTPS /*"| Caddy
    Android -->|"HTTPS /api/*, WSS /livekit/*"| Caddy
    Relay -->|"HTTP /api/app/android-release/webhook<br/>/internal/deploy · /internal/ops-deploy"| Caddy

    Caddy -->|"静态直出"| StaticWeb
    Caddy -->|"反代 /api/*, /health*"| Gateway
    Caddy -->|"反代 /livekit/*"| LiveKit
    Caddy -->|"反代 :19100 / :19101"| OpsSvcs

    Gateway <-->|"HTTP /v1/sessions/* :18201 & voice-{prepare,commit}"| VoiceMedia
    VoiceMedia <-->|"Room/Track/DataChannel :7880"| LiveKit
    VoiceMedia -->|"POST /v1/turn-predict :18202 (160ms)"| TurnDetector
    VoiceMedia <-->|"WS /ws/tts 双向流 & /tts :19880"| CosyVoice
    VoiceMedia -->|"持久 HTTP/2 SSE 直连"| LLM
    Gateway -->|"试听/探活 :19880"| CosyVoice

    Gateway --> PG
    Gateway --> Redis
    Gateway --> RabbitMQ
    Gateway --> MinIO
    Gateway --> Milvus
    Gateway --> LLM
    Gateway --> MinerU
    Gateway --> SMTP
```

### 2.2 Dell G15 节点进程、端口与托管边界清单

所有后端与中间件端口均严格绑定 `127.0.0.1` 回环地址（仅 Caddy `:443` 面向公网，`:19000` 仅绑定 WireGuard 内网 `10.77.44.3` 且限制来源 `10.77.44.1`）：

| 服务 / 进程 | 监听地址与端口 | 托管方式 | 说明与边界 |
| :--- | :--- | :--- | :--- |
| **Caddy** | `:443`（公网 HTTPS）<br/>`10.77.44.3:19000`（WireGuard 内网） | 宿主机 `systemd (system)`：`caddy.service` | 唯一公网 TLS 入口；直出 `/srv/agent-react-web`；反代 `/api/*` 与 `/health*` 至 `:18000`、`/livekit/*` 至 `:7880`；内网 `:19000` 转发 Android Webhook 至 `:18000` 及部署 Hook 至 `:19100`/`:19101`。 |
| **gateway-server** | `127.0.0.1:18000` | 宿主机 `systemd (--user)`：`agent-react-gateway.service` | Rust 控制面网关、SSE 推送、Outbox Relay 与后台 MQ Worker；启动前执行 `--check-config`，`MemoryMax=1536M`，不绑定 `voice-media`。 |
| **voice-media** | `127.0.0.1:18201` | 宿主机 `systemd (--user)`：`agent-react-voice-media.service` | Rust 实时语音媒体引擎（LiveKit WebRTC / Silero VAD v5 / 后台流式 Paraformer / SenseVoiceSmall / 两阶段打断 / 持久 HTTP/2 直连 LLM）；启动前执行 `--check`，`MemoryMax=3G`，依赖 `livekit` 与 `cosyvoice-tts`。 |
| **agent-turn-detector** | `127.0.0.1:18202` | 宿主机 `systemd (--user)`：`agent-turn-detector.service` | 纯 CPU ONNX 双信号神经判停服务（Smart Turn v3.2 + LiveKit turn-detector v0.4.1-intl，`MemoryMax=1536M`），提供 `POST /v1/turn-predict`（160ms 超时自动回退启发式）。 |
| **LiveKit SFU** | `127.0.0.1:7880`（HTTP/WS）<br/>`7881`（RTC TCP）<br/>`50000-50100/udp`（RTC UDP） | 宿主机 `systemd (--user)`：`agent-react-livekit.service`（经 `start-livekit`） | 生产优先运行官方静态二进制 `livekit-server`（宿主机网络，`livekit.yaml` 禁用 IPv4 STUN）；下载失败时自动回退至锁定版本 Podman 容器。本地开发亦可通过 `deploy/docker-compose.yml` 容器启动（`7880/7881/7882`）。 |
| **CosyVoice2-0.5B** | `127.0.0.1:19880` | 宿主机 `systemd (--user)`：`cosyvoice-tts.service` | 独立本地 GPU 克隆音色流式 TTS 推理进程（`MemoryMax=8G`，`COSYVOICE_TOKEN_HOP_LEN=25`），提供 `GET /health`、`POST /tts`（试听/预热）与 `WS /ws/tts`（双向流 24kHz mono s16le PCM），含 2 个本地克隆音色并叠加 3 个 Edge-TTS 音色。 |
| **PostgreSQL 16** | `127.0.0.1:5432` | Podman 容器：`agent-react-postgres`（由 `agent-react-infra.service` 编排） | 主关系数据库（7 Schema / 33 表），每日由宿主机 `agent-pg-backup.timer` 逻辑备份。 |
| **Redis 7** | `127.0.0.1:6379` | Podman 容器：`agent-react-redis`（`agent-react-infra.service`） | 开启 AOF；统一承载 Redis Streams（`Last-Event-ID` 断线续传）、邮箱验证码/限流与热缓存。 |
| **RabbitMQ 3** | `127.0.0.1:5672`（AMQP）<br/>`127.0.0.1:15672`（管理 UI） | Podman 容器：`agent-react-rabbitmq`（`agent-react-infra.service`） | 异步任务队列（`q.resource.cleanup`、`q.knowledge.ingest`、`q.chat.compliance`、`q.memory.extract`）+ 三级延迟重试 + DLQ。 |
| **MinIO** | `127.0.0.1:9000`（S3 API）<br/>`127.0.0.1:9001`（Console） | Podman 容器：`agent-react-minio`（`agent-react-infra.service`） | 原始知识库文档、解析断点、克隆音色参考音频与预编码声纹特征对象存储。 |
| **Milvus Standalone** | `127.0.0.1:19530`（gRPC）<br/>`127.0.0.1:9091`（HTTP/Health） | Podman 容器：`agent-react-milvus`（`agent-react-infra.service`） | 仅服务文字聊天混合检索（稠密+稀疏）与长期记忆；生产经 `compose.override.yml` 启用 `ETCD_USE_EMBED=true` 与 `COMMON_STORAGETYPE=local`（本地开发 compose 默认配独立 `etcd` 容器）。 |
| **已退役旧服务** | — | 已禁用/退役 | `agent-react-web.service`（旧 nginx 容器）、`agent-react-api.service` / `agent-react-worker.service`（旧 Python 服务）不再承载生产流量。 |

---

## 3. Rust Workspace 分层与目标文件结构树

### 3.1 现状诊断（2026-12-13 代码基线）

当前 Cargo Workspace（`Cargo.toml`）包含 3 个成员，共约 2.35 万行纯 Rust 代码：

| Crate | 当前位置 | 现状文件与行数痛点 |
| :--- | :--- | :--- |
| `gateway-server` | `crates/gateway-server/`（14,931 行含测试） | `src/http.rs` 已达 **2,076 行**（集路由分发、鉴权中间件、所有领域 Handler、TCP HTTP 监听与单测于一体）；`src/pg_stores.rs` 达 **1,313 行**（将 User、Conversation、ModelCatalog 的 PG 与内存仓储及业务逻辑混在单文件）；`src/prod_adapters.rs` 达 **1,144 行**（混杂 Redis/MinIO/Milvus/探活）；`src/crypto.rs` 达 **985 行**。此外 `knowledge`、`console`、`updates`、`sessions` 目前仍部分使用内存 Stub，尚未全部接通 PG。 |
| `ai-runtime` | `crates/ai-runtime/`（7,953 行） | `src/prod_adapters.rs` 达 **1,855 行**（混杂 LLM SSE、CosyVoice2、Milvus、MinIO 适配器）；`src/voice_bridge.rs`（1,090 行）、`src/agent.rs`（1,077 行）、`src/rag.rs`（1,005 行）、`src/http_client.rs`（975 行）、`src/workers.rs`（932 行）均接近或超过千行，需按子职责拆目录。 |
| `voice-media` | `voice-media/` | 位于仓库根目录（`Cargo.toml` 成员为 `"voice-media"`），已完成模块化重构：删除旧 `session.rs`、`livekit_bridge.rs` 与单体 `rtc_engine.rs`，拆分为 `src/rtc/{mod,registry,room_session,uplink,turn_executor}.rs` + `SignalingBus`，`signaling.rs` 改用 `serde_json` 标准 Proto3 oneof JSON（11 下行含 `turn_start` + 4 上行含 `kb_ids`）。 |

### 3.2 目标 Rust Workspace 文件结构树

为支撑长期演进并严格执行**单文件 <= 650 行、按领域垂直切分、基础设施与领域解耦**的架构规范，Workspace 对齐稳定版 Rust 工具链并采用标准 Rust 生态 crate（`tokio`、`reqwest`、`serde`/`serde_json`、`r2d2_postgres`、`redis`、`lapin` 等），目标目录树规划如下：

```text
agent-react/
├── Cargo.toml                              # Workspace 根配置
├── contracts/                              # 单一契约真相源（OpenAPI 3.1 + Protobuf）
│   ├── openapi.yaml
│   └── proto/agent/                        # 演进目标：去掉无意义 v2 目录前缀
│       ├── common.proto
│       ├── ai_engine.proto
│       ├── events.proto
│       └── voice_signaling.proto
├── crates/
│   ├── gateway-server/                     # [二进制] HTTP/SSE 控制面网关 + Outbox Relay + MQ 调度
│   │   ├── Cargo.toml
│   │   ├── src/
│   │   │   ├── main.rs                     # CLI (--check-config) 与优雅停机入口
│   │   │   ├── lib.rs                      # 依赖注入装配 (AppState / build_app)
│   │   │   ├── config.rs                   # 环境变量加载与启动期强校验
│   │   │   ├── http/                       # 传输层（薄壳：解析、鉴权、响应编码、路由表）
│   │   │   │   ├── mod.rs                  # 顶层路由分发与公共上下文
│   │   │   │   ├── server.rs               # 阻塞/并发 TCP HTTP/SSE 服务器与优雅停机
│   │   │   │   ├── request.rs              # HttpRequest / HttpResponse / 错误码统一封装
│   │   │   │   ├── middleware.rs           # Bearer 鉴权、RBAC 权限校验、限流与 CORS
│   │   │   │   ├── health.rs               # /health 与 /health/ready 并发探针
│   │   │   │   └── json.rs                 # 轻量 JSON 编解码（迁自 src/json.rs）
│   │   │   ├── infra/                      # 基础设施层（严禁反向依赖 modules/）
│   │   │   │   ├── mod.rs
│   │   │   │   ├── crypto/                 # 迁自 src/crypto.rs
│   │   │   │   │   ├── mod.rs              # CipherEngine trait、SHA-256/HMAC/Base64
│   │   │   │   │   ├── jwt.rs              # HS256 JWT 签发与校验
│   │   │   │   │   ├── sec01.rs            # 可逆认证加密与 key_version 轮换
│   │   │   │   │   └── sec02.rs            # X-Client-Pubkey 校验与 enc:v1:... 信封封装
│   │   │   │   ├── outbound_guard.rs       # 出站 SSRF 防护（DNS/私网段/回环/元数据 IP 拦截）
│   │   │   │   ├── pg/                     # 迁自 src/pg.rs
│   │   │   │   │   ├── mod.rs              # PgClient / 连接池与事务辅助
│   │   │   │   │   └── wire.rs             # PostgreSQL Wire Protocol v3 编解码
│   │   │   │   ├── redis/                  # 迁自 src/streams.rs + prod_adapters.rs (Redis 部分)
│   │   │   │   │   ├── mod.rs              # RESP2 客户端与连接复用
│   │   │   │   │   ├── streams.rs          # EventStreamHub 与 Last-Event-ID 断线续传
│   │   │   │   │   └── rate_limit.rs       # 验证码冷却、登录频控与幂等缓存
│   │   │   │   ├── mq/                     # 迁自 src/mq.rs
│   │   │   │   │   ├── mod.rs              # 队列/交换机拓扑常量与 MessageBroker trait
│   │   │   │   │   ├── outbox.rs           # Transactional Outbox Relay (infra.outbox_events)
│   │   │   │   │   ├── idempotency.rs      # 消费幂等租约 (infra.consumed_events)
│   │   │   │   │   └── cleanup_consumer.rs # q.resource.cleanup 消费者
│   │   │   │   ├── minio.rs                # MinIO S3 客户端（迁自 prod_adapters.rs）
│   │   │   │   ├── milvus.rs               # Milvus REST 客户端（迁自 prod_adapters.rs）
│   │   │   │   ├── llm.rs                  # 上游 OpenAI/DashScope 兼容流式客户端（迁自 src/llm.rs）
│   │   │   │   ├── mail.rs                 # SMTP 发信邮箱池调度与连通测试
│   │   │   │   └── probe.rs                # 依赖就绪并发探针（迁自 prod_adapters.rs）
│   │   │   └── modules/                    # 8 大业务领域模块（每个模块严格三层：handler/service/repository）
│   │   │       ├── mod.rs
│   │   │       ├── auth/                   # 迁自 src/auth.rs + pg_stores.rs (PgUserStore)
│   │   │       │   ├── mod.rs
│   │   │       │   ├── handler.rs          # /api/auth/* 路由处理
│   │   │       │   ├── service.rs          # 注册/登录/刷新/登出/验证码/可用性校验
│   │   │       │   ├── repository.rs       # identity.{users,sessions,refresh_tokens,roles,user_roles}
│   │   │       │   └── types.rs
│   │   │       ├── models/                 # 迁自 src/models.rs + pg_stores.rs (ModelCatalog*)
│   │   │       │   ├── mod.rs
│   │   │       │   ├── handler.rs          # /api/models/*, /api/meta/models, /api/admin/models/*
│   │   │       │   ├── service.rs          # 平台 CRUD、模型 CRUD、职责绑定、额度与引用守卫
│   │   │       │   ├── bailian.rs          # 百炼目录同步与免费额度刷新
│   │   │       │   ├── repository.rs       # model_catalog.{platforms,models,role_bindings,revision}
│   │   │       │   └── types.rs
│   │   │       ├── conversations/          # 迁自 src/conversations.rs + pg_stores.rs (PgConversationStore)
│   │   │       │   ├── mod.rs
│   │   │       │   ├── handler.rs          # /api/conversations/* + Android /api/chat-thread/* 兼容
│   │   │       │   ├── service.rs          # 线程列表/创建/重命名/置顶/删除/消息查询
│   │   │       │   ├── repository.rs       # conversation.{threads,messages}
│   │   │       │   └── types.rs
│   │   │       ├── runs/                   # 从 http.rs 流式对话 & ai-runtime 桥接拆出
│   │   │       │   ├── mod.rs
│   │   │       │   ├── handler.rs          # :stream, /api/chat/stream, /api/chat/resume, /api/approvals/*, /api/chat/events
│   │   │       │   ├── service.rs          # AgentLoop 调度、HITL 恢复、合规 CAS、长期记忆召回注入
│   │   │       │   ├── repository.rs       # conversation.{run_attempts,tool_calls,hitl_requests}, memory.*
│   │   │       │   └── types.rs
│   │   │       ├── knowledge/              # 替代 http.rs 现有空 stub
│   │   │       │   ├── mod.rs
│   │   │       │   ├── handler.rs          # /api/knowledge/*（含 /bases/* 与 Android 兼容路径）
│   │   │       │   ├── service.rs          # 知识库 CRUD、文档上传/入库投递、混合检索、MinerU 凭据
│   │   │       │   ├── repository.rs       # knowledge.{user_settings,bases,documents,ingestion_jobs,parent_chunks}
│   │   │       │   └── types.rs
│   │   │       ├── voice/                  # 从 http.rs 语音端点拆出
│   │   │       │   ├── mod.rs
│   │   │       │   ├── handler.rs          # /api/voice/{voices,sessions,config,preview,webrtc/session,profiles/*}
│   │   │       │   ├── service.rs          # LiveKit Token 签发、CosyVoice2 试听/克隆、voice-media 调度
│   │   │       │   ├── repository.rs       # identity.voice_profiles
│   │   │       │   └── types.rs
│   │   │       ├── console/                # 迁自 src/console.rs
│   │   │       │   ├── mod.rs
│   │   │       │   ├── handler.rs          # /api/admin/* 与 /api/console/* 兼容路由
│   │   │       │   ├── users_service.rs    # 用户管理、SEC-01 密码查看/重置、强制踢线
│   │   │       │   ├── rbac_service.rs     # 角色与权限矩阵管理
│   │   │       │   ├── content_service.rs  # 系统设置、提示词版本/重置、公告、API 开关
│   │   │       │   ├── mail_service.rs     # 发信邮箱池 CRUD、启停与测试发送
│   │   │       │   ├── analytics_service.rs# system.daily_metrics 聚合看板
│   │   │       │   ├── repository.rs       # system.{settings,system_prompts,announcements,mail_accounts,daily_metrics}
│   │   │       │   └── types.rs
│   │   │       └── app_updates/            # 迁自 src/updates.rs
│   │   │           ├── mod.rs
│   │   │           ├── handler.rs          # /api/updates/android/* & /api/app/android-release/*
│   │   │           ├── service.rs          # HMAC Webhook 验签、版本入库、SSE 广播
│   │   │           └── repository.rs       # system.app_releases
│   │   └── tests/
│   │       ├── integration_tests.rs
│   │       └── prod_adapters_tests.rs
│   │
│   └── ai-runtime/                         # [共享库] AgentLoop / 混合 RAG / 语音推理桥接 / MQ Workers
│       ├── Cargo.toml
│       └── src/
│           ├── lib.rs
│           ├── agent/                      # 迁自 src/agent.rs
│           │   ├── mod.rs                  # AgentLoop / AgentConfig / Turn 执行
│           │   ├── tools.rs                # Tool trait / ToolRegistry / HITL 挂起
│           │   └── persistence.rs          # PlaintextMessageRecord / MessagePersistence
│           ├── rag/                        # 迁自 src/rag.rs
│           │   ├── mod.rs                  # HybridRagPipeline
│           │   ├── parser.rs               # MinerUParser / ParsedDocument / SourceAnchor
│           │   ├── chunker.rs              # ParentChildChunker / 50 字 Contextual Retrieval
│           │   └── retrieval.rs            # HybridEmbedder / MilvusHybridStore / RRF / Reranker
│           ├── voice_bridge/               # 迁自 src/voice_bridge.rs
│           │   ├── mod.rs                  # VOICE_RAG_ENABLED 默认关闭（运行时/会话配置）/ CancellationToken
│           │   ├── asr.rs                  # StreamingAsr 单遍流式识别
│           │   ├── cosyvoice.rs            # CosyVoice2Bridge (:19880) / 4-6 字微切分 / 24kHz PCM
│           │   └── speaker_cache.rs        # SpeakerPromptCache (MinIO + 内存声纹特征缓存)
│           ├── workers/                    # 迁自 src/workers.rs
│           │   ├── mod.rs                  # 队列常量与 QueueConsumer
│           │   ├── knowledge_ingest.rs     # q.knowledge.ingest
│           │   ├── compliance.rs           # q.chat.compliance（放行 0 写库，违规 CAS + Streams）
│           │   └── memory_extract.rs       # q.memory.extract + <30ms FastMemoryRecallInjector
│           └── adapters/                   # 迁自 src/http_client.rs + src/prod_adapters.rs
│               ├── mod.rs
│               ├── http_client.rs          # HTTP/TLS + SSE 流式客户端（基于 reqwest / tokio 等标准 Rust 生态 crate）
│               ├── llm_sse.rs              # OpenAI / DashScope SSE 适配器
│               ├── cosyvoice_http.rs       # CosyVoice2-0.5B HTTP PCM 流适配器
│               ├── milvus_rest.rs          # Milvus 混合召回 REST 适配器
│               └── minio_s3.rs             # MinIO S3 声纹与文档读写适配器
│
└── voice-media/                            # [二进制] 独立 LiveKit WebRTC 实时语音媒体引擎 (:18201, MemoryMax=3G)
    ├── Cargo.toml                          # 独立二进制 Crate
    └── src/
        ├── main.rs                         # --check 与 --serve --bind 127.0.0.1:18201
        ├── lib.rs
        ├── rtc/
        │   ├── mod.rs                      # SignalingBus (Arc<Room> + AtomicU64 单调序号发布总线)
        │   ├── registry.rs                 # VoiceEngine / RAII 会话注册表 / 进房与首句并发预热
        │   ├── room_session.rs             # LiveKit 房间生命周期 / 600s 空闲超时 / 24kHz 下行音轨
        │   ├── uplink.rs                   # 16kHz 上行主循环 (Silero VAD v5 + Paraformer + 双信号判停 + 打断)
        │   └── turn_executor.rs            # 严格串行回合执行器 (问候快路径 / HTTP2 直连 LLM -> 双向流 TTS)
        ├── rtc_control.rs                  # 客户端 4 种 DataChannel 控制指令分发
        ├── signaling.rs                    # serde_json 标准 Proto3 oneof JSON (11 下行 + 4 上行)
        ├── asr_pipeline.rs                 # TurnAsrPipeline + 280ms 预滚 + UtteranceFilter 滤噪
        ├── vad_silero.rs                   # Silero VAD v5 (min_silence_duration=0.10)
        ├── asr_streaming.rs                # 后台流式 Paraformer (仅辅助判停与打断，不推 transcript_partial)
        ├── asr_sensevoice.rs               # SenseVoiceSmall 句尾精修
        ├── turn.rs                         # BargeInController (30ms SoftPause -> 150ms HardCancel / Resume)
        ├── turn_detector.rs                # DualTurnDetectorClient (:18202, 160ms 超时回退启发式)
        ├── greeting.rs                     # GreetingCache (首轮纯问候 RAM <10ms TTFA)
        ├── llm_client.rs                   # voice-prepare (含 warmup) -> HTTP/2 SSE 直连 -> voice-commit
        ├── tts_client.rs                   # CosyVoice2 (/ws/tts 双向流 + /tts) / Edge-TTS 客户端
        ├── playback.rs                     # 24kHz PCM 队列 + 20ms WebRTC Pacer
        ├── audio.rs                        # 280ms 预滚环形缓冲、零堆分配 RMS/重采样、30ms 淡入淡出
        └── sherpa_ffi.rs                   # libloading 动态加载 sherpa-onnx C-API
```

### 3.3 现有文件向目标结构树的平滑迁移映射

拆分过程遵循**零功能回退、每步均可独立通过 `python3 scripts/verify.py rust`** 的增量重构策略：

| 现有文件路径 | 现状行数 | 平滑迁移目标 | 拆分步骤要点 |
| :--- | :---: | :--- | :--- |
| `crates/gateway-server/src/http.rs` | 2,076 | `http/{mod,server,request,middleware,health}.rs` + 各 `modules/*/handler.rs` | 先抽离 `http/{request,server,health}`，再按领域逐个把 `handle_*` 迁入 `modules/<domain>/handler.rs`，最后将 `http/mod.rs` 收敛为纯路由表。 |
| `crates/gateway-server/src/pg_stores.rs` | 1,313 | `modules/{auth,conversations,models}/repository.rs` + `modules/models/service.rs` | 将 `PgUserStore` 归入 `auth/repository.rs`、`PgConversationStore` 归入 `conversations/repository.rs`、`PgModelCatalogStore` 与 `UserModelCatalogService` 归入 `models/`，并补齐其余模块的 PG Repository。 |
| `crates/gateway-server/src/prod_adapters.rs` | 1,144 | `infra/{redis,minio,milvus,probe}.rs` | 按中间件拆分为独立文件，保留 `InMemory*` 测试替身在各自模块 `#[cfg(test)]` 或 trait 同文件。 |
| `crates/gateway-server/src/crypto.rs` | 985 | `infra/crypto/{mod,jwt,sec01,sec02}.rs` | 保持 `pub use` 兼容导出，拆分 JWT、SEC-01、SEC-02 为清晰子模块。 |
| `crates/gateway-server/src/pg.rs` / `mq.rs` / `streams.rs` / `llm.rs` / `json.rs` | 253–742 | `infra/pg/`、`infra/mq/`、`infra/redis/streams.rs`、`infra/llm.rs`、`http/json.rs` | 保持外部 trait 签名稳定，先移动目录并补充 `mod.rs` 再细化子文件。 |
| `crates/gateway-server/src/{auth,models,conversations,console,updates}.rs` | 279–827 | 对应 `modules/{auth,models,conversations,console,app_updates}/` | 每个领域收口为 `handler.rs` + `service.rs` + `repository.rs` + `types.rs`。 |
| `crates/ai-runtime/src/{agent,rag,voice_bridge,workers,prod_adapters,http_client}.rs` | 932–1,855 | `crates/ai-runtime/src/{agent,rag,voice_bridge,workers,adapters}/` | 保持 `crates/ai-runtime/src/lib.rs` 顶层导出兼容，将 `prod_adapters.rs`（1,855 行）拆为 4 个独立适配器文件。 |

---

## 4. React 19 Web 前端目标文件结构树

### 4.1 现状与历史 `f5a4fd9` 功能对比

- **当前 `frontend/src/`（43 个源码/测试文件）**：已完成 React 19 + Tailwind v4 + React Router 7 + Zustand 5 + TanStack Query/Table + LiveKit Client 的干净骨架，涵盖 `auth`、`chat`、`console`（内含 `ModelCatalogPanel` 与 `ModelConfigWorkspace`）、`knowledge`、`voice` 基础页面，以及 `shared/api/sseStream.ts` 与 `shared/lib/secretTransport.ts`（WebCrypto SEC-02 解密）。
- **相对历史 `f5a4fd9` 待补齐/归位的领域模块**：
  1. `models` 独立领域化：当前 `ModelConfigWorkspace.tsx` 与 `ModelCatalogPanel.tsx` 暂放在 `features/console/` 下，目标应独立为 `features/models/`（含平台编辑器、模型编辑器、百炼额度弹窗、职责自动选择与音色引用恢复）。
  2. `diagnostics` 诊断抽屉独立领域化：继承 `f5a4fd9` 的 `InspectorDrawer`、`SseInspectorView`、`SourceTabView` 与事件日志。
  3. `chat` 补齐角色模型选择器、知识库选择器、引用溯源（`SourceCitations`）、节点状态条与工具调用卡片、HITL 三态卡片（审批/参数编辑/用户输入）与附件上传。
  4. `voice` 补齐 LiveKit 通话 Hook（`useLiveKitVoiceCall`）、声纹复刻注册（`VoiceEnrollmentSection`）、音色试听（`useVoiceSample`）与音频帧队列播放。
  5. `console` 补齐 7 个管理子标签（用户管理+SEC-01 密码查看/重置、角色与权限树、系统 API 开关、系统提示词版本/重置、公告、发信邮箱池+连通测试、Recharts 运行指标看板）。

### 4.2 目标 React 19 Web 文件结构树

```text
frontend/src/
├── main.tsx                                # React 19 根挂载
├── App.tsx                                 # 根组件包装（Providers + RouterProvider + Toaster）
├── styles/
│   └── index.css                           # Tailwind v4 主题变量与基础样式
├── app/                                    # 应用壳层、路由与全局会话协调
│   ├── Providers.tsx                       # QueryClientProvider / Theme / Auth 初始化
│   ├── router.tsx                          # 路由表 (/login, /, /knowledge, /models, /console)
│   ├── RouteElements.tsx                   # 路由级 React.lazy + Suspense + 权限守卫
│   ├── AppLayout.tsx                       # 顶栏/侧边栏/公告横幅统一布局
│   └── SettingsLayout.tsx                  # 设置类子页面布局
├── protocol/                               # 与 contracts/openapi.yaml 严格对齐的 TypeScript 类型契约
│   ├── common.ts                           # 通用分页、错误码与响应包装
│   ├── auth.ts                             # 用户、会话、登录/注册/刷新/验证码类型
│   ├── models.ts                           # 平台、模型、额度、职责绑定与 SEC-02 密文字段
│   ├── conversations.ts                    # 会话、明文消息、工具调用、HITL、合规与 SSE 事件
│   ├── knowledge.ts                        # 知识库、文档、入库作业、父子切块与检索命中
│   ├── voice.ts                            # 音色目录、复刻档案、LiveKit 会话与 DataChannel 信令
│   ├── console.ts                          # 用户/RBAC/提示词/公告/邮箱池/日指标类型
│   └── health.ts                           # /health 与 /health/ready 类型（含单测）
├── shared/                                 # 跨领域无业务耦合的基础设施与通用 UI
│   ├── api/
│   │   ├── http.ts                         # 统一 fetch 客户端（自动注入 Bearer + X-Client-Pubkey + 401 刷新）
│   │   ├── error.ts                        # ApiError 标准化解析
│   │   └── sseStream.ts                    # Last-Event-ID 断线续传与指数退避 SSE 引擎（含单测）
│   ├── lib/
│   │   ├── cn.ts                           # clsx + tailwind-merge
│   │   ├── format.ts                       # 时间、字节、额度、耗时格式化
│   │   ├── secretTransport.ts              # WebCrypto RSA-OAEP + AES-GCM SEC-02 解密（含单测）
│   │   └── versionCheck.ts                 # 检测 <meta name="app-git-sha"> 提示新版本刷新
│   ├── hooks/
│   │   ├── useClipboardCopy.ts
│   │   ├── useReconnectingSse.ts
│   │   └── useTransportSecretField.ts      # 敏感字段按需解密显示 Hook
│   └── components/
│       ├── DataTable.tsx                   # TanStack Table 通用数据表
│       ├── PillBadge.tsx                   # 统一胶囊徽章（仅显示状态/属性，不渲染冗余图标）
│       └── ui/                             # Radix UI 封装（Dialog, Popover, Select, Switch, Tabs, Button, Input）
└── features/                               # 7 大前端垂直业务域（严禁跨 feature 直接读写内部 store）
    ├── auth/                               # 认证与路由守卫
    │   ├── authApi.ts
    │   ├── authStore.ts                    # Token / 当前用户 / 权限集合
    │   ├── AuthGuard.tsx                   # RequireAuth / RequireAdmin / RequirePermission
    │   ├── AuthPage.tsx                    # 登录 / 注册切换页
    │   ├── components/                     # LoginForm / RegisterForm / AuthShowcasePanel
    │   └── hooks/                          # useAvailabilityCheck / useEmailCodeCooldown
    ├── chat/                               # 文字对话工作台（含 SSE 流式渲染、工具、HITL、合规）
    │   ├── chatApi.ts
    │   ├── chatStore.ts                    # 会话列表、流式增量 reducer、活跃流注册表
    │   ├── ChatWorkspace.tsx
    │   └── components/
    │       ├── ConversationSidebar.tsx     # 线程列表、置顶、重命名、删除
    │       ├── MessageList.tsx             # 细粒度流式消息与思考链渲染
    │       ├── MarkdownRenderer.tsx        # react-markdown + remark-gfm + rehype-highlight
    │       ├── ChatComposer.tsx            # 输入框、附件、知识库选择器、模型角色选择、语音入口
    │       ├── ToolCallCard.tsx            # 工具调用入参/结果卡片
    │       ├── HitlDecisionCard.tsx        # 审批 / 参数编辑 / 用户输入统一决策卡片
    │       ├── ComplianceAlertCard.tsx     # 异步合规拦截与替换提示卡片
    │       └── SourceCitations.tsx         # RAG 页码/段落溯源引用条
    ├── models/                             # 用户自带模型与平台配置中心（从 features/console 独立）
    │   ├── modelsApi.ts
    │   ├── ModelConfigWorkspace.tsx        # 平台列表 + 模型目录 + 职责绑定总控页
    │   ├── PlatformEditor.tsx              # 平台连接与 SEC-02 API Key 加密提交/解密查看
    │   ├── ModelEditor.tsx                 # 模型参数（temperature/max_tokens/dimensions/disable_thinking）
    │   ├── ModelCatalogPanel.tsx           # 模型目录表与免费额度进度列
    │   ├── BailianQuotaDialog.tsx          # 百炼目录一键同步与额度同步
    │   └── useAutoSelectDefaultRoles.ts    # 职责默认绑定辅助
    ├── knowledge/                          # 知识库与文档入库/混合检索工作台
    │   ├── knowledgeApi.ts
    │   ├── KnowledgeWorkspace.tsx
    │   └── components/
    │       ├── KnowledgeBaseSidebar.tsx    # 知识库列表与创建/编辑/删除
    │       ├── KnowledgeDocumentList.tsx   # 文档列表、入库状态 SSE 实时更新、重试/启停/删除
    │       ├── DocumentIngestDialog.tsx    # 拖拽上传（react-dropzone）与 MinerU 凭据配置
    │       ├── KnowledgeChunkSettingsForm.tsx # 父子切块与 Contextual Retrieval 参数
    │       └── KnowledgeRetrievePanel.tsx  # 混合检索在线调试与分数/页码查看
    ├── voice/                              # LiveKit WebRTC 实时语音通话与克隆音色管理
    │   ├── voiceApi.ts
    │   ├── voiceCallReducer.ts             # 通话状态机（含单测）
    │   ├── useLiveKitVoiceCall.ts          # LiveKit Room / Track / DataChannel 控制器
    │   ├── VoiceCallOverlay.tsx            # 单一全屏/浮层通话界面（含打断状态与实时字幕）
    │   ├── VoiceSettings.tsx               # ASR/TTS 音色选择与设备设置
    │   ├── VoiceEnrollmentSection.tsx      # 参考音频上传与 CosyVoice2 声纹克隆
    │   └── VoiceProfileList.tsx            # 私有复刻音色列表与试听
    ├── console/                            # 管理员后台（RequireAdmin 守卫）
    │   ├── consoleApi.ts
    │   ├── ConsoleWorkspace.tsx            # 多标签管理壳层
    │   ├── AnnouncementBanner.tsx          # 全局已发布公告横幅
    │   ├── UserManagement.tsx              # 用户列表、状态切换、SEC-01 密码查看/重置、强制下线
    │   ├── RoleManagement.tsx              # 角色 CRUD 与 PermissionTree 权限分配
    │   ├── ApiManagement.tsx               # 系统受管 API 开关
    │   ├── PromptManagement.tsx            # 系统提示词编辑、版本记录与一键重置
    │   ├── AnnouncementManagement.tsx      # 公告 CRUD 与发布切换
    │   ├── MailManagement.tsx              # 发信邮箱池 CRUD、优先级与测试发信
    │   └── AnalyticsDashboard.tsx          # Recharts 日指标趋势与 KPI 概览
    └── diagnostics/                        # 开发者/排障诊断抽屉
        ├── diagnosticsStore.ts
        ├── InspectorDrawer.tsx             # 侧滑诊断抽屉
        ├── SseInspectorView.tsx            # 原始 SSE 事件时间线与 Last-Event-ID 查看
        └── SourceTabView.tsx               # 检索上下文与引用原始片段检查
```

---

## 5. Android 客户端对接映射

经只读核查 `/working_dir/c_ab846c8af4753935/repo-android/android/app/src/main/java/com/agentreact/android/`，Android 客户端已完整实现全栈业务界面，采用 Clean 分层结构：

### 5.1 Android 实际包结构

| 包路径（`com.agentreact.android.*`） | 核心职责 |
| :--- | :--- |
| `core/network/` | `AuthorizedHttpTransport`（自动 Bearer 注入与 `/api/auth/refresh` 静默刷新）、`SecretTransport`（SEC-02 RSA-OAEP+AES-GCM 客户端信封解密）、`SseStreamClient`（`Last-Event-ID` 断线续传）、`PreferencesStore` 及 `models/*Models.kt`（6 份协议模型）。 |
| `core/audio/` & `core/voice/` & `voice/` | `NativeAudioEngine`、`VoiceCallForegroundService`、`VoicePreviewPlayer`、`SherpaOnnxSpeechProcessor`、`LocalVoiceModelManager`（端侧 ASR 模型下载）与 `LiveKitVoiceTransport` / `VoiceCallController` / `VoiceSignalingCodec`。 |
| `core/update/` | `AppUpdater` 与 `AppUpdateCoordinator`（检测最新版本 + SSE 实时监听发版 + SHA-256 校验安装）。 |
| `core/media/` | `DeviceMediaRepository` 与 `AttachmentMessageComposer`。 |
| `data/repository/` | 6 大仓储：`AuthRepository`、`ChatRepository`、`ModelConsoleRepository`、`KnowledgeRepository`、`VoiceConfigRepository`、`AdminConsoleRepository`。 |
| `ui/` | 完整 Jetpack Compose 界面：`auth/`、`chat/`（含 `ChatInspectorDrawer`、`ComplianceViolationCard`、`ChatStreamReducer`）、`models/`、`knowledge/`、`voice/`、`console/tabs/`（7 个管理 Tab）、`settings/`、`navigation/`、`theme/`。 |

### 5.2 Web 与 Android 统一 API 契约及必须保留的兼容路径

`gateway-server` 对 Web 与 Android 暴露同一套业务逻辑与数据结构；为保证现有 Android 客户端零破坏升级，路由层须同时支持**标准 REST 路径**与下表核实的 **Android 既有路径**：

| 业务域 | 标准 REST 契约路径（Web 优先） | Android 实际调用路径（必须保留兼容） | 当前 `gateway-server` 状态 |
| :--- | :--- | :--- | :--- |
| **认证 (`auth`)** | `POST /api/auth/login`、`POST /api/auth/register`、`POST /api/auth/send-code`、`POST /api/auth/refresh`、`GET /api/auth/me`、`POST /api/auth/logout` | `POST /api/auth/login`、`POST /api/auth/refresh`、`GET /api/auth/me`、`POST /api/auth/logout` | `/auth/refresh` 待补齐；其余已实现 |
| **会话 (`conversations`)** | `GET/POST /api/conversations`、`GET /api/conversations/{id}/messages`、`PATCH /api/conversations/{id}`、`PATCH /api/conversations/{id}/pin`、`DELETE /api/conversations/{id}` | `GET /api/chat-thread/list`、`POST /api/chat-thread/create`、`POST /api/chat-thread/rename`、`POST /api/chat-thread/pin`、`POST /api/chat-thread/delete`、`GET /api/chat-thread/messages?thread_id=`、`GET /api/chat-thread/state?thread_id=` | `list/create/pin/delete/messages` 已接通；`rename` 与 `state` 待补齐 |
| **执行流 (`runs`)** | `POST /api/conversations/{id}/messages:stream`、`POST /api/approvals/{id}/decision`、`GET /api/streams/{topic}` | `POST /api/chat/stream`、`POST /api/chat/resume`、`GET /api/chat/events`（用户级异步合规事件 SSE） | `/conversations/{id}/messages:stream` 已实现；Android `/chat/stream`、`/chat/resume`、`/chat/events` 待挂载统一服务 |
| **模型目录 (`models`)** | `GET /api/models`、`GET /api/models/list?include_secrets=`、`GET /api/meta/models`、`POST /api/models/platforms/{create,update,delete,import-bailian}`、`POST /api/models/{create,update,delete,set-role}` | 完全一致：`GET /api/meta/models`、`GET /api/models/list?include_secrets=true|false`（SEC-02）、`POST /api/models/platforms/{create,update,delete,import-bailian}`、`POST /api/models/{create,update,delete,set-role}` | 除 `import-bailian` 待补齐外，其余均已实现并落库 PG |
| **知识库 (`knowledge`)** | `GET/POST /api/knowledge/bases`、`GET/POST/DELETE /api/knowledge/bases/{id}/documents`、`POST /api/knowledge/bases/{id}/search` | `GET /api/knowledge/list`、`POST /api/knowledge/{create,update,update-config,delete}`、`POST /api/knowledge/document-{upload,ingest,retry,toggle,delete}`、`POST /api/knowledge/retrieve` | 当前仅占位 Stub，需在 M3 阶段全量接通 PG + MinIO + Milvus + MQ |
| **实时语音 (`voice`)** | `GET /api/voice/voices`、`POST /api/voice/sessions`、`GET /api/voice/config`、`POST /api/voice/preview` | `GET /api/voice/config`、`POST /api/voice/preview`、`POST /api/voice/webrtc/session`、`GET /api/voice/asr-model/download`、`GET /api/voice/asr-model/streaming-zipformer/download` | `voices/sessions/config` 已有骨架；`webrtc/session`、`preview` 与端侧 ASR 模型分发待接通 |
| **控制台 (`console`)** | `GET /api/admin/users`、`GET /api/admin/users/{id}/password`、`POST /api/admin/users/{id}/reset-password`、`GET /api/admin/roles`、`GET/POST/PATCH /api/admin/announcements` | `GET/POST /api/console/users*`、`/api/console/roles*`、`/api/console/permissions`、`/api/console/apis*`、`/api/console/prompts*`、`/api/console/mail-accounts*`、`/api/console/announcements*`、`GET /api/announcements/active`、`GET /api/console/analytics/overview?days=` | 当前为部分内存实现，需按 07 模块补齐 PG 与 `/api/console/*` 兼容映射 |
| **应用更新 (`app_updates`)** | `POST /api/updates/android/webhook`、`GET /api/updates/android/latest`、`GET /api/streams/updates` | `POST /api/app/android-release/webhook`、`GET /api/app/android-release/latest`、`GET /api/app/android-release/events`（SSE） | `webhook` 与 `latest` 双路径已兼容；`/app/android-release/events` SSE 别名与 PG 持久化待补齐 |

---

## 6. PostgreSQL 7 Schema / 33 表总览与跨模块所有权矩阵

> **架构核实说明**：`deploy/migrations/001_schema.sql` 是唯一权威数据库定义，实际包含 **7 个 Schema、33 张表**（注：旧版简述文档 `docs/architecture.md` 中提到的 `chat`/`voice`/`console`/`outbox` Schema 名称已过时，实际 Schema 名为 `identity`、`conversation`、`model_catalog`、`knowledge`、`system`、`infra`、`memory`）。  
> **数据所有权与逻辑外键红线**：每张表**有且仅有 1 个领域模块拥有写权限（Owner）**；跨模块严禁直接 `INSERT/UPDATE/DELETE` 其他模块的表，必须通过对应模块的 Service 接口或 `infra.outbox_events` 异步事件协作；全库 SQL 严禁声明物理 `FOREIGN KEY` / `REFERENCES` 约束，所有关联一致性与级联清理通过应用层事务 + PostgreSQL Transactional Outbox + RabbitMQ `q.resource.cleanup` 显式保障。

### 6.1 7 Schema 汇总

| Schema | 表数量 | 职责概述 |
| :--- | :---: | :--- |
| `identity` | 8 | 账户、RBAC 角色权限、可撤销会话、刷新令牌、私有复刻音色 |
| `conversation` | 5 | 会话线程、执行尝试、明文消息、工具调用、HITL 审批与合规状态 |
| `model_catalog` | 4 | 个人平台连接、模型参数与额度追踪、职责绑定、目录版本 |
| `knowledge` | 5 | 知识库、用户解析凭据、文档、入库作业、父块 |
| `system` | 7 | 系统配置、提示词、公告、Android 发版记录、发信邮箱、日运行指标、迁移记录 |
| `infra` | 2 | Transactional Outbox 与事件消费幂等去重表 |
| `memory` | 2 | 长期记忆条目与提炼作业（仅用于文字聊天，严禁进入语音链路） |
| **合计** | **33** | — |

### 6.2 33 表唯一写入所有权与只读消费矩阵

| # | Schema.Table | 唯一写模块 (Owner) | 允许只读模块 (Read-Only) | 核心用途与关键约束 |
| :-: | :--- | :--- | :--- | :--- |
| 1 | `identity.users` | `auth`（注：`console` 仅经 `auth` Service 改状态/密码） | `console`、`conversations`、`models`、`knowledge`、`voice` | 用户主表；`password_hash`（SEC-01 可逆加密）+ `password_key_version`；触发器自动初始化 `model_catalog.revision`。 |
| 2 | `identity.roles` | `console`（RBAC 子服务） | `auth` | RBAC 角色定义（`is_system` 保护内置角色）。 |
| 3 | `identity.permissions` | `console`（RBAC 子服务 / 迁移初始化） | `auth` | 原子权限码字典。 |
| 4 | `identity.role_permissions` | `console`（RBAC 子服务） | `auth` | 角色-权限关联矩阵。 |
| 5 | `identity.user_roles` | `console`（新建注册时由 `auth` 赋默认角色） | `auth` | 用户-角色映射。 |
| 6 | `identity.sessions` | `auth`（`console` 踢线经 `auth` Service） | `console` | 可撤销会话记录（含 `ip_address`、`expires_at`、`revoked_at`）。 |
| 7 | `identity.refresh_tokens` | `auth` | — | 单次轮换 Refresh Token 哈希（`token_hash` + `used_at`）。 |
| 8 | `identity.voice_profiles` | `voice` | `models`（引用守卫） | 用户私有克隆音色、MinIO 参考音频与声纹特征 URI（`pending/ready/failed`）。 |
| 9 | `conversation.threads` | `conversations` | `runs`、`console`（统计） | 会话线程、标题来源（`default/auto/manual`）与置顶时间。 |
| 10 | `conversation.run_attempts` | `runs` | `conversations`、`console`（统计） | 单轮执行尝试（`start/resume`、`running/completed/interrupted/cancelled/error`）。 |
| 11 | `conversation.messages` | `runs`（创建消息与合规 CAS；删除随线程由 `conversations` 协调） | `conversations`、`ai-runtime`（记忆提炼/合规） | 明文消息与思考链、`seq` 序号、`metadata` JSONB 及异步合规状态字段。 |
| 12 | `conversation.tool_calls` | `runs` | `conversations` | 工具调用入参、结果、状态与耗时。 |
| 13 | `conversation.hitl_requests` | `runs` | `conversations` | HITL 审批/参数编辑/用户输入挂起请求与决策审计。 |
| 14 | `model_catalog.platforms` | `models` | `runs`、`knowledge`、`voice` | 用户自建平台连接与 SEC-01 `api_key_ciphertext`。 |
| 15 | `model_catalog.models` | `models` | `runs`、`knowledge`、`voice`、`console` | 用户模型目录（`chat/embedding/rerank/asr/tts/vision`）、参数与免费额度追踪。 |
| 16 | `model_catalog.role_bindings` | `models` | `runs`、`knowledge`、`voice` | 用户各职责默认模型绑定。 |
| 17 | `model_catalog.revision` | `models`（及 `identity.users` 插入触发器） | `runs`、`knowledge` | 个人目录乐观版本号，用于缓存失效。 |
| 18 | `knowledge.user_settings` | `knowledge` | — | 用户级 MinerU 解析凭据（`mineru_token_ciphertext`）。 |
| 19 | `knowledge.bases` | `knowledge` | `runs`、`models`（引用守卫） | 知识库元数据、`embedding_model`、`rerank_model` 生成列与切块/检索配置。 |
| 20 | `knowledge.documents` | `knowledge` | `runs`、`console`（统计） | 文档元信息、MinIO `storage_path`、启停状态与 `ready` 父子块计数约束。 |
| 21 | `knowledge.ingestion_jobs` | `knowledge`（含 `ai-runtime` 入库 Worker） | `console` | 入库作业状态机（`queued/parsing/indexing/succeeded/failed`）、租约锁与活跃单文档唯一索引。 |
| 22 | `knowledge.parent_chunks` | `knowledge`（含 `ai-runtime` 入库 Worker） | `runs`（检索回查父块原文） | 父块正文与章节路径 `section_path`，按 `(doc_id, chunk_index)` 唯一。 |
| 23 | `system.settings` | `console` | `auth`（如 `registration_enabled`）、各模块 | 全局键值系统配置（JSONB）。 |
| 24 | `system.system_prompts` | `console` | `runs`、`voice` | 受管系统提示词与版本号。 |
| 25 | `system.announcements` | `console` | 全体登录用户（只读已发布） | 站内公告（`info/warning/important`）。 |
| 26 | `system.app_releases` | `app_updates` | `console` | Android 发版记录（`version_code` 唯一、强制 `https://` 下载地址与 SHA-256）。 |
| 27 | `system.mail_accounts` | `console` | `infra/mail`（发信调度） | SMTP 发信邮箱池、`password_ciphertext`、优先级与熔断错误记录。 |
| 28 | `system.daily_metrics` | `console`（指标聚合/异步增量） | `console`（看板查询） | 日维度活跃用户、运行次数、上传文档、发信与 API 请求计数。 |
| 29 | `system.schema_migrations` | `infra`（迁移脚本 `scripts/db_migrate.py`） | `console` / 健康检查 | SQL 迁移版本与校验和台账。 |
| 30 | `infra.outbox_events` | `infra/mq`（各模块在同一 PG 事务内通过 Outbox 接口写入，Relay 推进状态） | `console`（运维排查） | Transactional Outbox 事件表（`pending/processing/published/failed` + 租约锁）。 |
| 31 | `infra.consumed_events` | `infra/mq`（各 MQ 消费者通过幂等接口写入） | `console`（运维排查） | 消费者幂等去重与处理中租约表（`PRIMARY KEY (consumer, event_key)`）。 |
| 32 | `memory.entries` | `runs`（含 `ai-runtime` 记忆提炼 Worker） | `runs`（文字聊天 `<30ms` 召回） | 长期记忆条目（`profile/preference/fact/project/instruction`）及 Milvus 映射 ID；**严禁 `voice` 读取**。 |
| 33 | `memory.extraction_jobs` | `runs`（含 `ai-runtime` 记忆提炼 Worker） | `console` | 长期记忆异步提炼作业台账。 |

---

## 7. 跨模块依赖规则、安全模型与演进路线

### 7.1 模块依赖 DAG（严格单向，禁止循环依赖）

```mermaid
flowchart BT
    Infra["infra/*<br/>(pg / redis / mq / minio / milvus / llm / mail / crypto / outbound_guard)"]
    AiRuntime["crates/ai-runtime<br/>(agent / rag / voice_bridge / workers / adapters)"]
    Auth["modules/auth"]
    Models["modules/models"]
    Conversations["modules/conversations"]
    Knowledge["modules/knowledge"]
    Voice["modules/voice"]
    Runs["modules/runs"]
    Console["modules/console"]
    AppUpdates["modules/app_updates"]
    Http["http/* 传输层路由"]

    Infra --> Auth
    Infra --> Models
    Infra --> Conversations
    Infra --> Knowledge
    Infra --> Voice
    Infra --> Runs
    Infra --> Console
    Infra --> AppUpdates

    AiRuntime --> Runs
    AiRuntime --> Knowledge
    AiRuntime --> Voice

    Auth --> Models
    Auth --> Conversations
    Auth --> Knowledge
    Auth --> Voice
    Auth --> Runs
    Auth --> Console

    Models --> Knowledge
    Models --> Voice
    Models --> Runs

    Conversations --> Runs
    Knowledge --> Runs

    Auth --> Http
    Models --> Http
    Conversations --> Http
    Knowledge --> Http
    Voice --> Http
    Runs --> Http
    Console --> Http
    AppUpdates --> Http
```

**强制边界约束**：
1. `infra/*` 与 `crates/ai-runtime` 不得反向导入 `gateway-server/src/modules/*`。
2. `voice` 默认路径保持零 RAG / 零工具开销（`VOICE_RAG_ENABLED` 默认 `false`，作为运行时/会话级配置控制），默认语音热路径不耦合 `knowledge` 或 `memory`。
3. `models` 删除平台或模型前，通过只读引用检查接口（`reference_guard`）核验 `knowledge.bases` 与 `identity.voice_profiles` 是否存在活跃引用，非 `force=true` 时拒绝删除；`models` 不直接操作其他模块表。
4. `console` 对用户密码/会话的变更统一调用 `auth` Service，不绕过认证状态机直接改表。

### 7.2 安全模型

1. **SEC-01（落库认证加密与密钥轮换）**：
   - 采用 `AES-256-GCM` 可逆认证加密（经 `CipherEngine` trait 与标准 Rust 加密生态 crate 实现），所有密文携带 `key_version`（用户密码对应 `password_key_version`），支持多版本解密与登录/保存时平滑升级至最新 `active_key_version`。
   - 覆盖字段：`identity.users.password_hash`、`model_catalog.platforms.api_key_ciphertext`、`knowledge.user_settings.mineru_token_ciphertext`、`system.mail_accounts.password_ciphertext`。
2. **SEC-02（传输层 Fail-Closed 混合信封）**：
   - 客户端生成临时 RSA-2048 密钥对，将 SPKI DER 公钥经 Base64 编码放入 `X-Client-Pubkey` 请求头；服务端校验公钥合法性与长度范围（`256..=4096` 字节），用随机 AES-256 密钥加密敏感值并用客户端公钥包裹 AES 密钥，输出 `enc:v1:...`。
   - 缺失公钥一律返回 `null`（绝不降级明文）；非法或弱公钥一律返回 `400 INVALID_CLIENT_PUBKEY`。
3. **出站 SSRF 防护（`infra/outbound_guard.rs`）**：
   - 针对用户自定义的模型 `base_url`（含 `custom` / `ollama` 平台）与外部解析地址，请求发出前强制校验协议（仅允许 `http`/`https`，生产默认推荐 `https`）、解析目标 IP 并拦截回环地址（`127.0.0.0/8`、`::1`）、链路本地与云元数据网段（`169.254.0.0/16`、`fe80::/10`）、私有网段（`10.0.0.0/8`、`172.16.0.0/12`、`192.168.0.0/16`、`fc00::/7`）及重定向绕过；仅显式白名单的本地受信服务（如内部 `:19880` CosyVoice2 或管理员显式放行的本机 Ollama）可豁免。
4. **认证、RBAC 与最小暴露面**：
   - Access Token 为短期 HS256 JWT，Refresh Token 单次轮换并绑定可撤销 `identity.sessions`；Webhook 接口强制 HMAC-SHA256 签名验证与常量时间比对；宿主机中间件仅监听 `127.0.0.1`。

### 7.3 并发、幂等与可靠性约定

- **无全局写锁的并发模型**：同一会话的多条请求与异步合规审核不再竞争全局 `RunGate` 锁；消息序号在事务内分配，合规结果仅在违规时执行原子条件更新（CAS），放行路径 0 写库。
- **Transactional Outbox + 消费幂等**：业务删除（文档/知识库/音色/会话）与后台作业投递在同一 PostgreSQL 事务中写入 `infra.outbox_events`，由 `OutboxRelay` 租约拉取投递至 RabbitMQ；所有消费者（`q.resource.cleanup`、`q.knowledge.ingest`、`q.chat.compliance`、`q.memory.extract`）先在 `infra.consumed_events` 抢占 `(consumer, event_key)` 租约，失败走三级延迟重试与 DLQ，确保至少一次投递且最多一次生效。
- **SSE 断线续传与优雅停机**：实时事件统一经 Redis Streams 扇出，前端与 Android 携带 `Last-Event-ID` 自动重放断线窗口事件；`gateway-server` 收到 `SIGTERM` 后在 `TimeoutStopSec=20s` 内平滑收尾活跃连接。

### 7.4 本地验证门禁（`scripts/verify.py`）

每次代码变更合并前必须本地只读运行 `python3 scripts/verify.py all`，覆盖 3 项硬门禁：

| 子命令 | 校验内容 | 通过标准 |
| :--- | :--- | :--- |
| `contracts` | 校验 `contracts/openapi.yaml`、`deploy/migrations/001_schema.sql` 存在性及 `protoc` 编译全部 `.proto` 文件 | 0 错误 |
| `rust` | `RUSTFLAGS="-D warnings" cargo test --workspace` | 全 Workspace 编译 0 warning 且全部单测/集成测试通过 |
| `frontend` | `npx tsc -b` + `npx eslint src -f json` + `npm test -- --run` | TypeScript 0 错误、ESLint 0 error、Vitest 全绿 |

### 7.5 分阶段演进落地路线

| 阶段 | 核心目标 | 涉及模块与产物 |
| :--- | :--- | :--- |
| **Phase 1：骨架拆分与核心持久化收口** | 拆解 `http.rs`（2,076 行）与 `pg_stores.rs`（1,313 行）至 `http/` + `infra/` + `modules/`；补齐 `auth`（Session/Refresh Token 落库）、`conversations`（Android `rename`/`state` 补齐）、`app_updates`（PG + SSE 别名）与 `outbound_guard.rs`。 | `01-auth`、`03-conversations`、`08-app-updates`、`09-infra-and-reliability` |
| **Phase 2：模型目录完善与对话执行引擎闭环** | 补齐百炼目录/额度同步与 `reference_guard`；将 `ai-runtime` 的 `AgentLoop`、工具调用、HITL 挂起恢复、异步合规 Worker（`q.chat.compliance`）与长期记忆 Worker（`q.memory.extract`）接通 `gateway-server` 与 Android `/api/chat/{stream,resume,events}`。 | `02-models`、`04-runs` |
| **Phase 3：混合 RAG 知识库与管理员控制台全量落库** | 将 `knowledge` 从空 Stub 升级为完整 PG + MinIO + Milvus + `q.knowledge.ingest` 闭环（MinerU + Contextual Retrieval + 父子切块 + RRF + Reranker）；将 `console` 7 大子能力全量接通 PG、SMTP 邮箱池与 `/api/console/*` 兼容路径。 | `05-knowledge`、`07-console` |
| **Phase 4：实时语音全链路与 Web 前端体验对齐** | 联调 `gateway-server` <-> `voice-media`（`:18201`）<-> LiveKit（`:7880`）<-> CosyVoice2（`:19880`），接通声纹复刻、试听与端侧 ASR 模型分发；Web 前端独立 `features/models` 与 `features/diagnostics`，补齐全部交互视图并与 `docs/deploy-contract.md` 同步更新。 | `06-voice`、Web `frontend/`、契约文档清理 |
