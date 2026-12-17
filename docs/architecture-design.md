# agent-react 全栈总架构与文件结构设计文档

> **文档日期**：2026-12-17（全量对齐全 Rust 四成员 Workspace、38 表基线、PSTN 代打电话与录音回放生产架构）  
> **适用仓库**：`agent-react`（只读对齐 `agent-react-android` 客户端与 `agent-react-ops` Dell G15 生产运维配置）  
> **权威基线**：`Cargo.toml`、`deploy/migrations/001_schema.sql`、`deploy/docker-compose.yml`、`Makefile`、`agent-react-ops/nodes/debian/` 及历史提交 `f5a4fd9`

---

## 1. 总体架构目标与设计原则

### 1.1 技术栈与总体定位

`agent-react` 是面向自托管单节点 GPU 生产环境（Dell G15 `debian-g15`，公网域名 `agent.wdg.ccwu.cc`）的全栈 AI 智能体与实时语音通话平台：

- **全 Rust 后端（零 Python 业务运行时）**：后端收口为单一 Cargo Workspace（`Cargo.toml`），编译产出 **3 个独立常驻二进制**（`gateway-server`、`voice-media`、`pstn-bridge`）并共享 **1 个核心路由库 Crate**（`ai-runtime`）。实时语音与 PSTN 专题设计详见 [`docs/voice/architecture.md`](./voice/architecture.md)、[`docs/voice/state-machine.md`](./voice/state-machine.md)、[`docs/voice/protocol.md`](./voice/protocol.md) 与 [`docs/voice/pstn-design.md`](./voice/pstn-design.md)。
- **独立语音推理进程**：宿主机独立运行两个本地推理进程，均仅绑定 `127.0.0.1` 且不承载任何业务状态或数据库访问：
  - `cosyvoice-tts.service`（本地 GPU 多引擎 TTS 网关，监听 `127.0.0.1:19880`，`MemoryMax=8G`，默认 `Qwen3-TTS` 原生双工流，控制台支持热切 `CosyVoice3` / `CosyVoice2`），提供 `/ws/tts` 双向 WebSocket 流式合成与 `/tts` 试听/预热；
  - `agent-turn-detector.service`（CPU ONNX 双信号神经判停，监听 `127.0.0.1:18202`，`MemoryMax=1536M`），融合 Smart Turn v3.2 与 LiveKit turn-detector v0.4.1-intl。
- **React 19 Web 客户端（Host Caddy 直出，无 nginx）**：基于 React 19 + TypeScript + Vite + Tailwind CSS v4 构建，静态产物直接发布至宿主机 `/srv/agent-react-web`，由宿主机 `caddy.service` 直出（传统容器化 nginx `agent-react-web.service` 已退役）。
- **Android 原生客户端**：基于 Kotlin + Jetpack Compose + OkHttp + LiveKit SDK（位于 `agent-react-android/android/`），与 Web 共享同一套 `gateway-server` HTTP/SSE/WebRTC 控制面契约，并保留历史移动端路径兼容。

### 1.2 核心设计原则（不可违背的工程铁律）

1. **零假模型 / 零假音色 / 零假回复**：
   - 严禁在后端代码、种子数据或前端状态中硬编码虚构模型、假音色或模拟 AI 回复。
   - 用户必须通过模型控制台配置自己的上游平台与 API Key（支持 `ollama`、`dashscope`、`openai`、`deepseek`、`custom`），未配置时显式返回空目录或明确错误提示。
   - 实时语音本地 GPU TTS（`cosyvoice-tts.service`）推理失败时必须显式返回 `Err(TtsError::Unavailable(_))`，严禁静默降级至其他音色或引擎。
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
        CFWorker["Cloudflare Worker 统一 Webhook 网关<br/>ci-hook.wdg.ccwu.cc -> IPv6 :443"]
    end

    subgraph HostSys["Dell G15 宿主机 · systemd (system)"]
        Caddy["caddy.service<br/>:443 HTTPS/QUIC (Cloudflare DNS-01)<br/>受保护 /internal/* 与业务反代"]
        StaticWeb["静态产物目录<br/>/srv/agent-react-web<br/>(/assets/*, /voice/*, index.html)"]
    end

    subgraph HostUser["Dell G15 宿主机 · systemd (--user)"]
        Gateway["agent-react-gateway.service<br/>Rust gateway-server · 127.0.0.1:18000<br/>HTTP/SSE API · Outbox Relay · MQ Workers"]
        VoiceMedia["agent-react-voice-media.service<br/>Rust voice-media · 127.0.0.1:18201 (MemoryMax=3G)<br/>Silero VAD v5 · Paraformer · SenseVoice · 两阶段打断"]
        PstnBridge["agent-react-pstn-bridge.service<br/>Rust pstn-bridge · 127.0.0.1:18203 (MemoryMax=256M)<br/>BlueZ HFP-HF · WebRTC APM · 接通后录音"]
        TurnDetector["agent-turn-detector.service<br/>双信号神经判停 · 127.0.0.1:18202 (MemoryMax=1536M)<br/>Smart Turn v3.2 + LiveKit turn-detector v0.4.1-intl"]
        LiveKit["agent-react-livekit.service<br/>livekit-server (宿主二进制优先)<br/>127.0.0.1:7880 信令 · 7881 TCP · 50000-50100 UDP"]
        CosyVoice["cosyvoice-tts.service<br/>多引擎本地 GPU TTS 网关 (MemoryMax=8G)<br/>127.0.0.1:19880 (Qwen3-TTS / CosyVoice3 / CosyVoice2)"]
        OpsSvcs["运维辅助服务<br/>agent-ops-agent :19101 · deploy-receiver :19100<br/>deploy-worker · cf-ipv6-ddns · agent-pg-backup.timer"]
    end

    subgraph InfraPodman["Podman 容器栈 · agent-react-infra.service (仅绑定 127.0.0.1)"]
        PG["PostgreSQL 16<br/>127.0.0.1:5432<br/>7 Schema / 38 表"]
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
    CFWorker -->|"HTTPS /api/app/android-release/webhook<br/>/internal/deploy · /internal/ops-deploy"| Caddy

    Caddy -->|"静态直出"| StaticWeb
    Caddy -->|"反代 /api/*, /health*"| Gateway
    Caddy -->|"反代 /livekit/*"| LiveKit
    Caddy -->|"反代 :19100 / :19101"| OpsSvcs

    Gateway <-->|"HTTP /v1/sessions/* :18201 & voice-{prepare,commit}"| VoiceMedia
    Gateway <-->|"HTTP /v1/calls/* :18203 & /api/pstn/internal/*"| PstnBridge
    VoiceMedia <-->|"Room/Track/DataChannel :7880"| LiveKit
    PstnBridge <-->|"三方房间音轨/DataChannel :7880"| LiveKit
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

所有后端与中间件端口均严格绑定 `127.0.0.1` 回环地址（仅 Caddy `:443` 面向公网，`/internal/{deploy,ops-deploy}` 需校验 `X-Deploy-Relay-Token` 且限体 `16KB`，其余 `/internal/*` 返回 `404`）：

| 服务 / 进程 | 监听地址与端口 | 托管方式 | 说明与边界 |
| :--- | :--- | :--- | :--- |
| **Caddy** | `:443`（公网 HTTPS + UDP QUIC） | 宿主机 `systemd (system)`：`caddy.service` | 唯一公网 TLS 入口（不监听 `80`）；直出 `/srv/agent-react-web`；反代 `/api/*` 与 `/health*` 至 `:18000`、`/livekit/*` 至 `:7880`；验头反代 `/internal/{deploy,ops-deploy}` 至 `:19100`/`:19101`。 |
| **gateway-server** | `127.0.0.1:18000` | 宿主机 `systemd (--user)`：`agent-react-gateway.service` | Rust 控制面网关、SSE 推送、Outbox Relay 与后台 MQ Worker；启动前执行 `--check-config`，`MemoryMax=1536M`，不绑定 `voice-media`。 |
| **voice-media** | `127.0.0.1:18201` | 宿主机 `systemd (--user)`：`agent-react-voice-media.service` | Rust 实时语音媒体引擎（LiveKit WebRTC / Silero VAD v5 / 后台流式 Paraformer / SenseVoiceSmall / 两阶段打断 / 持久 HTTP/2 直连 LLM / PSTN 外呼门控）；启动前执行 `--check`，`MemoryMax=3G`，依赖 `livekit`、`turn-detector` 与 `cosyvoice-tts`。 |
| **pstn-bridge** | `127.0.0.1:18203` | 宿主机 `systemd (--user)`：`agent-react-pstn-bridge.service` | Rust PSTN 代打电话三方房间桥接网关（BlueZ HFP-HF / Mock 驱动、WebRTC AEC3/NS/HPF/AGC 与重采样、未接通静音门控、接通后 16kHz 单声道录音旁路）；启动前执行 `--check`，`MemoryMax=256M`。 |
| **agent-turn-detector** | `127.0.0.1:18202` | 宿主机 `systemd (--user)`：`agent-turn-detector.service` | 纯 CPU ONNX 双信号神经判停服务（Smart Turn v3.2 + LiveKit turn-detector v0.4.1-intl，`MemoryMax=1536M`），提供 `POST /v1/turn-predict`（160ms 超时自动回退启发式）。 |
| **LiveKit SFU** | `127.0.0.1:7880`（HTTP/WS）<br/>`7881`（RTC TCP）<br/>`50000-50100/udp`（RTC UDP） | 宿主机 `systemd (--user)`：`agent-react-livekit.service`（经 `start-livekit`） | 生产优先运行官方静态二进制 `livekit-server`（宿主机网络，`livekit.yaml` 禁用 IPv4 STUN）；下载失败时自动回退至锁定版本 Podman 容器。本地开发亦可通过 `deploy/docker-compose.yml` 容器启动（`7880/7881/7882`）。 |
| **本地 GPU TTS 网关** | `127.0.0.1:19880` | 宿主机 `systemd (--user)`：`cosyvoice-tts.service` | 多引擎流式 TTS 网关（`MemoryMax=8G`，默认 `Qwen3-TTS` 原生双工流，控制台支持热切 `CosyVoice3` / `CosyVoice2`），提供 `GET /health`、`POST /tts`（试听/预热）与 `WS /ws/tts`（双向流 24kHz mono s16le PCM），含 3 个本地克隆音色并叠加 3 个 Edge-TTS 音色。 |
| **PostgreSQL 16** | `127.0.0.1:5432` | Podman 容器：`agent-react-postgres`（由 `agent-react-infra.service` 编排） | 主关系数据库（7 Schema / 38 表，含 5 张 PSTN 表），每日由宿主机 `agent-pg-backup.timer` 逻辑备份。 |
| **Redis 7** | `127.0.0.1:6379` | Podman 容器：`agent-react-redis`（`agent-react-infra.service`） | 开启 AOF；统一承载 Redis Streams（`Last-Event-ID` 断线续传）、邮箱验证码/限流与热缓存。 |
| **RabbitMQ 3** | `127.0.0.1:5672`（AMQP）<br/>`127.0.0.1:15672`（管理 UI） | Podman 容器：`agent-react-rabbitmq`（`agent-react-infra.service`） | 6 条异步业务队列（`q.resource.cleanup`、`q.knowledge.ingest`、`q.chat.compliance`、`q.memory.extract`、`q.mail.send`、`q.pstn.recording`）+ 三级延迟重试 + `q.dead_letter`。 |
| **MinIO** | `127.0.0.1:9000`（S3 API）<br/>`127.0.0.1:9001`（Console） | Podman 容器：`agent-react-minio`（`agent-react-infra.service`） | 原始知识库文档、解析断点、克隆音色参考音频、预编码声纹特征与 PSTN 通话录音 M4A 对象存储。 |
| **Milvus Standalone** | `127.0.0.1:19530`（gRPC）<br/>`127.0.0.1:9091`（HTTP/Health） | Podman 容器：`agent-react-milvus`（`agent-react-infra.service`） | 仅服务文字聊天混合检索（稠密+稀疏）与长期记忆；生产经 `compose.override.yml` 启用 `ETCD_USE_EMBED=true` 与 `COMMON_STORAGETYPE=local`（本地开发 compose 默认配独立 `etcd` 容器）。 |
| **已退役旧服务** | — | 已禁用/退役 | `agent-react-web.service`（旧 nginx 容器）、`agent-react-api.service` / `agent-react-worker.service`（旧 Python 服务）不再承载生产流量。 |

---

## 3. Rust Workspace 实际分层与文件结构树

### 3.1 四成员 Crate 职责总览（2026-12-17 现役结构）

当前 Cargo Workspace（`Cargo.toml`）包含 **4 个成员**，全部源码单文件严格控制在 `<= 650` 行：

| Crate | 位置 | 产物类型 | 核心职责 |
| :--- | :--- | :---: | :--- |
| `gateway-server` | `crates/gateway-server/` | 二进制（`:18000`） | 按 `core/`、`infra/`、`domains/{auth,chat,console,knowledge,models,pstn,updates,voice}/`、`server/` 四层分域组织的控制面网关、AgentLoop 与 MQ Workers |
| `ai-runtime` | `crates/ai-runtime/` | 共享库 | 对话路由状态图（`graph/{mod,routing,tests}.rs`）与上下文预算裁剪（`context.rs`） |
| `voice-media` | `crates/voice-media/` | 二进制（`:18201`） | 独立 LiveKit WebRTC 全双工语音媒体引擎（Silero VAD v5 + Paraformer + 双信号判停 + SenseVoiceSmall + 两阶段打断 + HTTP/2 直连 LLM + `/ws/tts` 双向流 + PSTN 外呼门控） |
| `pstn-bridge` | `crates/pstn-bridge/` | 二进制（`:18203`） | 独立 PSTN 代打电话三方房间桥接网关（BlueZ HFP-HF / Mock 驱动、WebRTC AEC3/NS/HPF/AGC 与多相重采样、未接通静音门控、接通后 16kHz 单声道录音旁路） |

### 3.2 现役 Rust Workspace 目录结构树

```text
agent-react/
├── Cargo.toml                              # Workspace 根配置（4 成员）
├── contracts/                              # 单一契约真相源（OpenAPI 3.1 + Protobuf）
│   ├── openapi.yaml
│   └── proto/agent/v2/
│       ├── common.proto
│       ├── ai_engine.proto
│       ├── events.proto
│       └── voice_signaling.proto           # 13 下行事件 + 9 上行指令定义
├── crates/
│   ├── gateway-server/                     # [二进制] HTTP/SSE 控制面网关 + Outbox Relay + MQ Workers
│   │   └── src/
│   │       ├── main.rs                     # CLI (--check-config) 与优雅停机入口
│   │       ├── lib.rs                      # 依赖注入装配 (AppState / build_app)
│   │       ├── core/                       # config.rs / crypto/{mod,primitives,tests}.rs / aes_gcm.rs / http_wire.rs / json.rs
│   │       ├── infra/                      # pg/ / pg_outbox.rs / pg_checkpoint.rs / redis_pool/ / streams.rs / mq.rs / rabbitmq_worker/ / minio_s3.rs / milvus_v2.rs / llm.rs / smtp.rs / ssrf.rs / internal_http.rs / health_probe.rs
│   │       ├── domains/                    # 8 大业务领域（均全量接入 PG + Redis + MQ）
│   │       │   ├── auth/                   # http.rs / service/{mod,tokens,types}.rs / pg.rs / store.rs
│   │       │   ├── chat/                   # http/{mod,streaming,threads,turn_prep,voice_rpc}.rs / llm_stream/ / pg/ / service.rs / store.rs
│   │       │   ├── console/                # http/{mod,apis_analytics,mail,prompts,milvus_control,tts_engines,users_roles}.rs / pg/ / service.rs
│   │       │   ├── knowledge/              # http/{mod,retrieve,upload}.rs / pg/
│   │       │   ├── models/                 # http/{mod,mutations}.rs / bailian/{mod,presets}.rs / catalog.rs / catalog_pg.rs / ext/
│   │       │   ├── pstn/                   # http.rs / persona_http.rs / assets_http.rs / assets_store.rs / call_control_http.rs / recording_http.rs / recording_store.rs / bridge_client.rs / policy.rs / prompt.rs / store.rs / summary.rs
│   │       │   ├── updates/                # mod.rs / pg.rs
│   │       │   └── voice/                  # mod.rs / pg.rs
│   │       └── server/                     # http_server/{mod,sse,tests}.rs / router.rs / aligned/ / ext/
│   ├── ai-runtime/                         # [共享库] 对话路由状态图与上下文裁剪
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── context.rs                  # 上下文窗口预算裁剪
│   │       └── graph/                      # mod.rs / routing.rs / tests.rs
│   ├── voice-media/                        # [二进制] 独立 LiveKit WebRTC 实时语音媒体引擎 (:18201, MemoryMax=3G)
│   │   └── src/
│   │       ├── main.rs / cli.rs / bootstrap.rs / http_server.rs / main_tests.rs / lib.rs
│   │       ├── rtc/                        # mod.rs (SignalingBus) / registry.rs / room_session.rs / uplink.rs / uplink_asr.rs / turn_executor/{mod,settlement,runners,tests}.rs / turn_tts.rs
│   │       ├── asr_pipeline/               # mod.rs / filter.rs / tests.rs
│   │       ├── denoiser.rs / timeline.rs / truncation.rs / replay.rs # GTCRN 降噪 / 时间轴观测 / 打断截断 / 离线 WAV 回放
│   │       ├── rtc_control.rs              # 9 种 DataChannel 控制指令分发
│   │       ├── signaling.rs                # serde_json 标准 Proto3 oneof JSON (13 下行 + 9 上行)
│   │       ├── control_tags.rs             # PSTN 流式标签拦截 ([DTMF:X] / [END_CALL] / [END_CALL:<reason>])
│   │       ├── pstn_policy.rs              # PSTN 单调生命周期门控与运营商失败播报识别
│   │       ├── asr_pipeline/               # TurnAsrPipeline + UtteranceFilter 滤噪
│   │       ├── vad.rs / vad_silero.rs / asr_streaming.rs / asr_sensevoice.rs / sherpa_ffi.rs
│   │       ├── turn.rs / turn_detector.rs / greeting.rs / llm_client/ / tts_client.rs / playback.rs / audio.rs
│   └── pstn-bridge/                        # [二进制] 独立 PSTN 三方房间桥接网关 (:18203, MemoryMax=256M)
│       ├── build.rs & csrc/msbc_shim.c     # BlueZ libsbc + spandsp PLC C FFI 封装
│       └── src/
│           ├── main.rs / lib.rs / http_api.rs / recorder.rs
│           ├── bridge_session.rs / bridge_io.rs
│           ├── audio_dsp.rs                # WebRTC AudioProcessingModule (AEC3/NS/HPF/AGC) + AudioResampler
│           └── driver/                     # mod.rs / bluez_hfp.rs / bluez_rfcomm.rs / bluez_sco.rs / hfp_at.rs / msbc.rs / mock.rs
```

---

## 4. React 19 Web 前端实际结构树

```text
frontend/src/
├── main.tsx                                # React 19 根挂载
├── app/                                    # 应用壳层、路由懒加载与会话协调
│   ├── App.tsx / providers.tsx / router.tsx / AppLayout.tsx / SettingsLayout.tsx / SettingsPanels.tsx / session.ts
├── protocol/                               # 与后端契约对齐的 TypeScript 类型定义（零 any）
│   ├── api.ts / auth.ts / console.ts / conversations.ts / events.ts / knowledge.ts / models.ts / voice.ts / voice.test.ts
├── shared/                                 # 跨领域基础设施与通用 UI
│   ├── api/                                # http.ts / sse.ts / error.ts
│   ├── lib/                                # secretTransport.ts (WebCrypto SEC-02) / versionCheck.ts / format.ts / cn.ts
│   ├── hooks/                              # 断线重连 SSE / 剪贴板 / 密文字段解密 Hook
│   └── components/                         # 通用 DataTable / PillBadge / Radix UI 封装
└── features/                               # 6 大前端垂直业务域（eslint no-restricted-imports 强制隔离）
    ├── auth/                               # 登录、注册、邮箱验证码冷却与可用性校验
    ├── conversations/                      # 文字对话工作台、SSE 流式渲染、工具卡片、HITL 卡片、合规拦截卡片与语音通话覆盖层
    ├── models/                             # 平台连接、模型目录、职责绑定、百炼导入与连接测试
    ├── knowledge/                          # 知识库管理、文档上传入库进度 SSE、混合检索与 MinerU 凭据（受控开关关闭时自动隐藏）
    ├── console/                            # 管理控制台（大屏指标、用户与 SEC-02 密码查看、RBAC、受控接口开关、提示词、公告、邮箱池、本地 TTS 引擎切换）
    └── diagnostics/                        # 右侧运维诊断抽屉（SSE 事件时间线与知识库引用溯源）
```

---

## 5. Android 客户端对接映射

### 5.1 Android 实际包结构（位于 `agent-react-android/android/`）

| 包路径（`com.agentreact.android.*`） | 核心职责 |
| :--- | :--- |
| `di/` | `AppContainer`：统一装配存储、网络、7 个领域 Repository、通讯录、媒体与 LiveKit/PSTN 语音协调器。 |
| `core/network/` | `AuthorizedHttpTransport`（IPv6 优先 DNS、Bearer 注入与 `/api/auth/refresh` 单飞刷新）、`SecretTransport`（SEC-02 客户端信封解密）、`SseStreamClient`（`Last-Event-ID` 断线续传）、`PreferencesStore` 及 `models/*Models.kt`（7 份协议模型含 `PstnModels.kt`）。 |
| `core/audio/` & `core/contacts/` & `voice/` | `VoiceCallForegroundService`、`VoicePreviewPlayer`、`PstnRecordingPlayerController`、`DeviceContactsRepository`、`LiveKitVoiceTransport`、`VoiceCallController`（9 态不可变 FSM）、`VoiceSignalingCodec`、`PstnCallCoordinator`、`PstnAssetsController`、`PstnBridgeStatusController`、`PstnCallStateReducer`、`PstnCallSignalingParser`、`PstnLiveKitObserver`。 |
| `core/update/` & `core/media/` | `AppUpdater`、`AppUpdateCoordinator`、`DeviceMediaRepository`、`AttachmentMessageComposer`。 |
| `data/repository/` | 7 大仓储：`AuthRepository`、`ChatRepository`、`ModelConsoleRepository`、`KnowledgeRepository`、`VoiceConfigRepository`、`AdminConsoleRepository`、`PstnCallRepository`。 |
| `ui/` | Jetpack Compose 界面：`auth/`、`chat/`（含 `ChatInspectorDrawer`、`PstnTranscriptClassifier`、`PstnTranscriptItems`）、`models/`、`knowledge/`、`voice/`（含 `PstnCallSetupSheet`、`PstnContactsPickerCard`、`PstnGatewayStatusCard`、`PstnCallMonitorOverlay`、`PstnCallMonitorComponents`、`PstnWhisperInputBar`、`PstnRecordingMiniPlayer`、`PstnCallReplaySheet`、`PstnAssetsCards`、`PstnPersonaEditorCard`）、`console/tabs/`（8 个管理 Tab 含 `TtsTab`）、`settings/`（含 `SettingsProfileSubPage`、`SettingsPstnSubPage`、`SettingsPstnDialogs`、`SettingsVoiceSubPage`）、`navigation/`、`theme/`（含顶部悬浮 `AppMessageHost` 与统一表单/确认弹窗 `FlDialogs`）。 |

### 5.2 Web 与 Android 统一 API 契约及保留的兼容路径

`gateway-server` 对 Web 与 Android 暴露同一套业务逻辑与数据结构，同时支持**标准 REST 路径**与 **Android 既有兼容路径**：

| 业务域 | 标准 REST 契约路径（Web 优先） | Android 兼容与调用路径 | 状态 |
| :--- | :--- | :--- | :---: |
| **认证 (`auth`)** | `POST /api/auth/{login,register,send-code,refresh,logout,change-password}`、`GET/PATCH /api/auth/me` | 与 Web 完全一致（含个人信息修改与改密） | 已全量接通 PG + Redis |
| **会话 (`conversations`)** | `GET/POST /api/conversations`、`GET /api/conversations/{id}/messages`、`PATCH /api/conversations/{id}`、`PATCH /api/conversations/{id}/pin`、`DELETE /api/conversations/{id}` | `GET /api/chat-thread/list`、`POST /api/chat-thread/{create,rename,pin,delete}`、`GET /api/chat-thread/{messages,state}?thread_id=` | 已全量接通 PG + Redis |
| **执行流 (`runs`)** | `POST /api/conversations/{id}/messages:stream`、`POST /api/conversations/{id}/runs/{run_id}:cancel`、`POST /api/approvals/{id}/decision`、`GET /api/streams/{topic}` | `POST /api/chat/{stream,resume}`、`GET /api/chat/events`、`GET /api/chat/runs/{run_id}/events` | 已全量接通 PG + Redis Streams + MQ |
| **模型目录 (`models`)** | `GET /api/models`、`GET /api/models/list?include_secrets=`、`GET /api/meta/models`、`POST /api/models/platforms/{create,update,delete,import-bailian}`、`POST /api/models/{create,update,delete,set-role,test-connection}` | 完全一致 | 已全量接通 PG + SEC-01/02 + SSRF |
| **知识库 (`knowledge`)** | `GET/POST /api/knowledge/bases`、`GET/POST/DELETE /api/knowledge/bases/{id}/documents`、`POST /api/knowledge/bases/{id}/search`、`GET/POST /api/knowledge/settings` | `GET /api/knowledge/list`、`POST /api/knowledge/{create,update,update-config,delete}`、`POST /api/knowledge/document-{upload,ingest,retry,toggle,delete,recommend-chunking}`、`POST /api/knowledge/retrieve`、`GET /api/knowledge/events` | 已全量接通 PG + MinIO + Milvus + MQ（受控开关关闭时返回 `403 API_DISABLED`） |
| **实时语音 (`voice`)** | `GET /api/voice/{voices,config}`、`POST /api/voice/{sessions,preview,transcribe,delete}` | `GET /api/voice/config`、`POST /api/voice/{preview,transcribe,webrtc/session}`、`GET /api/voice/asr-model/{info,download,streaming-zipformer/download}` | 已全量接通 `voice-media` + TTS 网关 |
| **PSTN 代打电话 (`pstn`)** | `GET /api/pstn/{status,persona,personas,templates,contacts,calls}`、`GET /api/pstn/calls/{by-thread/{thread_id},{call_id}/replay,{call_id}/recording}`、`POST /api/pstn/{persona,personas,personas/delete,templates,templates/delete,contacts,contacts/delete,bluetooth/pair}`、`POST /api/pstn/calls/{prepare,start,takeover,dtmf,whisper,hangup}` | 与 Web 共享同一套 `/api/pstn/*` 接口（当服务端未启用 PSTN 能力返回 `404` 时 Android 静默降级隐藏） | 已全量接通 PG + MinIO + MQ + `pstn-bridge` + `voice-media` |
| **控制台 (`console`)** | `GET /api/admin/users`、`GET /api/admin/users/{id}/password`、`POST /api/admin/users/{id}/reset-password`、`GET /api/admin/roles`、`GET/POST/PATCH /api/admin/announcements` | `GET/POST /api/console/{users*,roles*,permissions,apis*,prompts*,mail-accounts*,announcements*,tts/*}`、`GET /api/announcements/active`、`GET /api/console/analytics/overview?days=` | 已全量接通 PG + Redis + TTS 网关 |
| **应用更新 (`app_updates`)** | `POST /api/updates/android/webhook`、`GET /api/updates/android/{latest,check}`、`GET /api/streams/updates` | `POST /api/app/android-release/webhook`、`GET /api/app/android-release/{latest,events}` | 已全量接通 PG + Redis Streams |

## 6. PostgreSQL 7 Schema / 38 表总览与跨模块所有权矩阵

> **架构核实说明**：`deploy/migrations/001_schema.sql` 是唯一权威数据库定义，实际包含 **7 个 Schema、38 张表**（其中 `identity` 11 张表含 3 张 PSTN 资产表、`conversation` 7 张表含 2 张 PSTN 通话表）。  
> **数据所有权与逻辑外键红线**：每张表**有且仅有 1 个领域模块拥有写权限（Owner）**；跨模块严禁直接 `INSERT/UPDATE/DELETE` 其他模块的表，必须通过对应模块的 Service 接口或 `infra.outbox_events` 异步事件协作；全库 SQL 严禁声明物理 `FOREIGN KEY` / `REFERENCES` 约束，所有关联一致性与级联清理通过应用层事务 + PostgreSQL Transactional Outbox + RabbitMQ `q.resource.cleanup` 显式保障。

### 6.1 7 Schema 汇总

| Schema | 表数量 | 职责概述 |
| :--- | :---: | :--- |
| `identity` | 11 | 账户、RBAC 角色权限、可撤销会话、刷新令牌、私有复刻音色、PSTN 分身/联系人/模板 |
| `conversation` | 7 | 会话线程、执行尝试、明文消息、工具调用、HITL 审批、合规状态、PSTN 通话与事件时间线 |
| `model_catalog` | 4 | 个人平台连接、模型参数与额度追踪、职责绑定、目录版本 |
| `knowledge` | 5 | 知识库、用户解析凭据、文档、入库作业、父块 |
| `system` | 7 | 系统配置、提示词、公告、Android 发版记录、发信邮箱、日运行指标、迁移记录 |
| `infra` | 2 | Transactional Outbox 与事件消费幂等去重表 |
| `memory` | 2 | 长期记忆条目与提炼作业（仅用于文字聊天，严禁进入语音链路） |
| **合计** | **38** | — |

### 6.2 38 表唯一写入所有权与只读消费矩阵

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
| 8a | `identity.user_pstn_personas` | `pstn` | — | 用户第一人称代打分身档案（多套人设与默认标识）。 |
| 8b | `identity.pstn_contacts` | `pstn` | — | 常用外呼联系人档案（关系标签、专属备注、偏好分身、外呼次数）。 |
| 8c | `identity.pstn_call_templates` | `pstn` | — | 高频外呼场景模板（目标模板、开场白模板、补充说明）。 |
| 9 | `conversation.threads` | `conversations` | `runs`、`console`（统计） | 会话线程、标题来源（`default/auto/manual`）与置顶时间。 |
| 10 | `conversation.run_attempts` | `runs` | `conversations`、`console`（统计） | 单轮执行尝试（`start/resume`、`running/completed/interrupted/cancelled/error`）。 |
| 11 | `conversation.messages` | `runs`（创建消息与合规 CAS；删除随线程由 `conversations` 协调） | `conversations`、`ai-runtime`（记忆提炼/合规） | 明文消息与思考链、`seq` 序号、`metadata` JSONB 及异步合规状态字段。 |
| 12 | `conversation.tool_calls` | `runs` | `conversations` | 工具调用入参、结果、状态与耗时。 |
| 13 | `conversation.hitl_requests` | `runs` | `conversations` | HITL 审批/参数编辑/用户输入挂起请求与决策审计。 |
| 13a | `conversation.pstn_calls` | `pstn` | `conversations`、`console`（统计） | PSTN 外呼全生命周期主表（确认单草稿、拨号、Prompt 快照、接通时长、结束原因、总结与录音元数据 `recording_*`）。 |
| 13b | `conversation.pstn_call_events` | `pstn` | `conversations` | PSTN 通话过程时间线（对方 ASR、AI 发言、`whisper_hint` 提词、DTMF 与接管状态流转）。 |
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
| 29 | `system.schema_migrations` | `infra`（SQL 迁移台账） | `console` / 健康检查 | SQL 迁移版本与校验和台账。 |
| 30 | `infra.outbox_events` | `infra/mq`（各模块在同一 PG 事务内通过 Outbox 接口写入，Relay 推进状态） | `console`（运维排查） | Transactional Outbox 事件表（`pending/processing/published/failed` + 租约锁）。 |
| 31 | `infra.consumed_events` | `infra/mq`（各 MQ 消费者通过幂等接口写入） | `console`（运维排查） | 消费者幂等去重与处理中租约表（`PRIMARY KEY (consumer, event_key)`）。 |
| 32 | `memory.entries` | `runs`（含 `ai-runtime` 记忆提炼 Worker） | `runs`（文字聊天 `<30ms` 召回） | 长期记忆条目（`profile/preference/fact/project/instruction`）及 Milvus 映射 ID；**严禁 `voice` 读取**。 |
| 33 | `memory.extraction_jobs` | `runs`（含 `ai-runtime` 记忆提炼 Worker） | `console` | 长期记忆异步提炼作业台账。 |

---

## 7. 跨模块依赖规则、安全模型与演进路线

### 7.1 模块依赖 DAG（严格单向，禁止循环依赖）

```mermaid
flowchart BT
    Infra["infra/* + core/*<br/>(pg / redis_pool / mq / rabbitmq_worker / minio_s3 / milvus_v2 / llm / smtp / crypto / ssrf)"]
    AiRuntime["crates/ai-runtime<br/>(graph / context)"]
    Auth["domains/auth"]
    Models["domains/models"]
    Chat["domains/chat"]
    Knowledge["domains/knowledge"]
    Voice["domains/voice"]
    Pstn["domains/pstn"]
    Console["domains/console"]
    Updates["domains/updates"]
    Server["server/* (Axum HTTP/SSE 路由)"]

    Infra --> Auth
    Infra --> Models
    Infra --> Chat
    Infra --> Knowledge
    Infra --> Voice
    Infra --> Pstn
    Infra --> Console
    Infra --> Updates

    AiRuntime --> Chat

    Auth --> Models
    Auth --> Chat
    Auth --> Knowledge
    Auth --> Voice
    Auth --> Pstn
    Auth --> Console

    Models --> Knowledge
    Models --> Voice
    Models --> Pstn
    Models --> Chat

    Knowledge --> Chat

    Auth --> Server
    Models --> Server
    Chat --> Server
    Knowledge --> Server
    Voice --> Server
    Pstn --> Server
    Console --> Server
    Updates --> Server
```

**强制边界约束**：
1. `infra/*`、`core/*` 与 `crates/ai-runtime` 不得反向导入 `gateway-server/src/domains/*`。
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
3. **出站 SSRF 防护（`infra/ssrf.rs`）**：
   - 针对用户自定义的模型 `base_url`（含 `custom` / `ollama` 平台）与外部解析地址，请求发出前强制校验协议（仅允许 `http`/`https`，生产默认推荐 `https`）、解析目标 IP 并拦截回环地址（`127.0.0.0/8`、`::1`）、链路本地与云元数据网段（`169.254.0.0/16`、`fe80::/10`）、私有网段（`10.0.0.0/8`、`172.16.0.0/12`、`192.168.0.0/16`、`fc00::/7`）及重定向绕过；仅显式白名单的本地受信服务（如内部 `:19880` 本地 GPU TTS 网关或管理员显式放行的本机 Ollama）可豁免。
4. **认证、RBAC 与最小暴露面**：
   - Access Token 为短期 HS256 JWT，Refresh Token 单次轮换并绑定可撤销 `identity.sessions`；Webhook 接口强制 HMAC-SHA256 签名验证与常量时间比对；宿主机中间件仅监听 `127.0.0.1`。

### 7.3 并发、幂等与可靠性约定

- **无全局写锁的并发模型**：同一会话的多条请求与异步合规审核不再竞争全局 `RunGate` 锁；消息序号在事务内分配，合规结果仅在违规时执行原子条件更新（CAS），放行路径 0 写库。
- **Transactional Outbox + 消费幂等**：业务删除（文档/知识库/音色/会话）与后台作业投递在同一 PostgreSQL 事务中写入 `infra.outbox_events`，由 `OutboxRelay` 租约拉取投递至 RabbitMQ；所有消费者（`q.resource.cleanup`、`q.knowledge.ingest`、`q.chat.compliance`、`q.memory.extract`、`q.mail.send`、`q.pstn.recording`）先在 `infra.consumed_events` 抢占 `(consumer, event_key)` 租约，失败走三级延迟重试与 `q.dead_letter`，确保至少一次投递且最多一次生效。
- **SSE 断线续传与优雅停机**：实时事件统一经 Redis Streams 扇出，前端与 Android 携带 `Last-Event-ID` 自动重放断线窗口事件；`gateway-server` 收到 `SIGTERM` 后经共享 `watch` 通道主动结束长连接 SSE，在 `HTTP_GRACEFUL_DRAIN_SECS = 6s` 内排空在途请求并等待 RabbitMQ 消费者排空（上限 `10s`，受 systemd `TimeoutStopSec=20s` 约束）。

### 7.4 本地验证门禁（`Makefile` / 原生命令）

每次代码变更合并前必须在沙箱/本地只读运行 `make verify`（或直接执行对应原生命令），覆盖 3 项硬门禁：

| 子命令 | 校验内容 | 通过标准 |
| :--- | :--- | :--- |
| `contracts` | 校验 `contracts/openapi.yaml`、`deploy/migrations/001_schema.sql` 存在性及 `protoc` 编译全部 `.proto` 文件 | 0 错误 |
| `rust` | `RUSTFLAGS="-D warnings" cargo test --workspace` | 全 Workspace 编译 0 warning 且全部单测/集成测试通过 |
| `frontend` | `npx tsc -b` + `npx eslint src` + `npm test -- --run` | TypeScript 0 错误、ESLint 0 error、Vitest 全绿 |

### 7.5 架构落地里程碑总览

| 阶段 | 已交付核心成果 | 涉及模块与产物 |
| :--- | :--- | :--- |
| **Phase 1：骨架拆分与核心持久化收口** | 完成 `gateway-server` 四层分域拆分（`core/`、`infra/`、`domains/`、`server/`），全量接入 PostgreSQL 16、Redis 7 连接池、RabbitMQ 异步消费与 `ssrf.rs` 出站防护。 | `01-auth`、`03-conversations`、`08-app-updates`、`09-infra-and-reliability` |
| **Phase 2：模型目录完善与对话执行引擎闭环** | 落地百炼目录/额度同步、连接测试与引用守卫；打通无锁 `AgentLoop`、工具调用、HITL 挂起恢复、异步合规 Worker 与长期记忆召回注入。 | `02-models`、`04-runs-and-memory` |
| **Phase 3：混合 RAG 知识库与管理员控制台全量落库** | 接通 `knowledge.*` 5 表、MinIO 分片/断点、Milvus 混合检索与 `q.knowledge.ingest`；打通 `console` 全量 PG 治理、SMTP 邮箱池、受控接口开关与本地 TTS 引擎切换。 | `05-knowledge`、`07-console` |
| **Phase 4：实时语音与 PSTN 代打电话全链路闭环** | 上线独立 `voice-media`（`:18201`）与 `pstn-bridge`（`:18203`）、多引擎 GPU TTS 网关（`:19880`）、双信号神经判停（`:18202`）及 Web / Android 双端同构状态机与代打电话管理。 | `06-voice`、`docs/voice/pstn-design.md`、Web / Android 客户端 |
