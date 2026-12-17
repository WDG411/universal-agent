# agent-react 架构文档

## 1. 服务划分（全 Rust 后端 Cargo Workspace）

后端统一收口为单一 Rust Cargo Workspace，零 Go、零 Python 业务层，编译产出 **3 个独立运行二进制**，共享 **1 个内部核心库 Crate**：

- **`crates/gateway-server`（二进制，`:18000`，`MemoryMax=1536M`）**：对外 HTTP/SSE 控制面网关（Axum 0.8 + Tokio，优雅停机主动关闭长连接 SSE 并限制排空上限），按 `core/`、`infra/`、`domains/{auth,chat,console,knowledge,models,pstn,updates,voice}/`、`server/` 四层分域组织，负责 Auth/RBAC、SEC-01/SEC-02 密码与凭据加密、会话与明文消息管理（无 `RunGate` 写锁，采用原子 CAS 更新合规状态）、轻量无锁 `AgentLoop` 对话编排、文字聊天混合检索 RAG（MinerU + 父子切块 + Milvus 稠密/稀疏混合召回 + RRF + Reranker）、模型目录与额度追踪、管理员控制台（含受控接口开关与本地 TTS 引擎热切）、PSTN 代打电话确认单/录音 Range 回放/时间轴与会话治理、Android 发版 Webhook、统一 Redis Streams 断线续传扇出（`Last-Event-ID`）、PostgreSQL Transactional Outbox Relay（`LISTEN infra_outbox_ready`）、RabbitMQ `lapin` 6 条异步业务队列消费（`q.resource.cleanup`、`q.knowledge.ingest`、`q.chat.compliance`、`q.memory.extract`、`q.mail.send`、`q.pstn.recording` + 三级延迟重试 + `q.dead_letter`），以及统一基础设施层 `infra/`（`pg` 连接池、`redis_pool`、`minio_s3` SigV4、`milvus_v2`、`ssrf` 出站防 SSRF 校验、`internal_http`、`smtp`）。
- **`crates/voice-media`（二进制，`:18201`，`MemoryMax=3G`）**：独立 LiveKit WebRTC 实时语音媒体网关，内部模块化拆分为 `src/{main,cli,bootstrap,http_server}.rs`、`src/asr_pipeline/{mod,filter}.rs`、`src/rtc/{mod,registry,room_session,uplink,uplink_asr,turn_tts}.rs` 与 `src/rtc/turn_executor/{mod,settlement,runners}.rs`，配合 `denoiser.rs`（可选 GTCRN 在线降噪）、`truncation.rs`（按真实已播报比例截断打断回复）、`timeline.rs`（JSONL 时间轴观测）与 `replay.rs`（离线 WAV 回放 CLI），提供 280ms 预滚环形缓冲、Silero VAD v5（可选 TEN-VAD）+ 后台流式 **Paraformer**（仅辅助判停与打断确认，不推 `transcript_partial`）+ 双信号神经判停 `agent-turn-detector.service`（`:18202`，`MemoryMax=1536M`，支持多轮历史上下文拼接，160ms 超时回退启发式）+ SenseVoiceSmall 句尾精修及 `/v1/asr/transcribe` 独立语音转写 + `UtteranceFilter` 滤噪、双阶段柔和打断（`SoftPause` 30ms 淡出 → 150ms 确认 `HardCancel` 或咳嗽/附和词恢复）、首句问候 RAM 预合成快路径（`<10ms` TTFA）、`voice-prepare` + 持久 HTTP/2 直连上游 LLM SSE + `voice-commit`、本地 GPU 多引擎 TTS 网关（`:19880`，`MemoryMax=8G`）`/ws/tts` 双向流，以及 PSTN 外呼生命周期门控与流式控制标签拦截（`[DTMF:X]` / `[END_CALL]`）。与控制面解耦部署，业务发版不中断在线通话。详参 [`docs/voice/architecture.md`](./voice/architecture.md)。
- **`crates/pstn-bridge`（二进制，`:18203`，`MemoryMax=256M`）**：独立 PSTN 代打电话三方房间桥接网关，封装 `PstnDriver` 统一硬件抽象（`BluezHfpDriver` 直连 BlueZ D-Bus Profile1 HFP-HF + RFCOMM AT + `BTPROTO_SCO` / 预留 `UsbVoLteModemDriver` / `MockPstnDriver`），支持 HFP 1.7 16kHz mSBC 宽带语音（`libsbc` + `spandsp` PLC）与 8kHz CVSD 自动回退，内置 Google WebRTC `AudioProcessingModule`（AEC3/NS/HPF/AGC）与 `AudioResampler`、未接通静音门控、55s 振铃超时挂断、接通后 16kHz 单声道混音录音旁路（`recorder.rs`）与幂等终态归档回调。详参 [`docs/voice/pstn-design.md`](./voice/pstn-design.md)。
- **`crates/ai-runtime`（共享库 Crate）**：提供对话路由状态图（`graph/{mod,routing,tests}.rs`）与上下文窗口预算裁剪（`context.rs`），供 `gateway-server` 对话与语音准备路径复用。
- **`contracts/`**：OpenAPI 3.1 与 Protobuf 单一契约真相源。
- **`frontend/`**：React 19 + TypeScript + Tailwind v4 Web 客户端，按需路由懒加载、SEC-02 WebCrypto 本地信封解密、细粒度流式消息渲染与单一 LiveKit WebRTC 语音通话覆盖层。

## 2. 中间件职责边界

- **PostgreSQL 16**（`deploy/migrations/001_schema.sql`）：业务 7 Schema（`identity`, `conversation`, `model_catalog`, `knowledge`, `system`, `infra`, `memory`，共 38 张表，含 5 张 PSTN 持久化表）、明文消息/工具/HITL/合规状态表、Transactional Outbox 表，另支持 Rust 原生 `checkpoint.checkpoints` 状态快照表。
- **RabbitMQ 3**：强可靠后台任务（6 条业务队列：`q.resource.cleanup`、`q.knowledge.ingest`、`q.chat.compliance`、`q.memory.extract`、`q.mail.send`、`q.pstn.recording`）+ 三级阶梯延迟重试（`10s / 60s / 300s`）+ `q.dead_letter`。
- **Redis 7**：统一 **Redis Streams** 实时推送与 `Last-Event-ID` 断线续传 + 热缓存/限流/幂等防重。
- **MinIO**：原始文档、解析断点、克隆音色参考音频与预编码声纹特征、PSTN 通话录音 M4A（`pstn-recordings/`）与系统模型权重归档。
- **Milvus**：仅服务于文字聊天知识库（稠密 + 稀疏混合检索）与长期记忆，不进入默认语音链路；控制台关闭 `knowledge_entry` 开关时自动停服释放资源。
- **实时媒体与外部推理服务**：
  - Host Caddy（`:443`）反代 `/api/*` 至 `gateway-server`（`:18000`）、`/livekit/*` 至 LiveKit SFU（`:7880`，配合 `7881` TCP 与 `50000-50100/udp` 媒体端口）；
  - 独立语音媒体进程 `voice-media`（`127.0.0.1:18201`，`MemoryMax=3G`）；
  - 独立 PSTN 电话桥接进程 `pstn-bridge`（`127.0.0.1:18203`，`MemoryMax=256M`）；
  - 本地 CPU 双信号神经判停 `agent-turn-detector.service`（`127.0.0.1:18202`，`MemoryMax=1536M`，Smart Turn v3.2 + LiveKit turn-detector v0.4.1-intl）；
  - 本地 GPU 多引擎 TTS 网关 `cosyvoice-tts.service`（`127.0.0.1:19880`，`MemoryMax=8G`，默认 `Qwen3-TTS` 原生双工流，支持控制台热切 `CosyVoice3` / `CosyVoice2`，`/ws/tts` 双向流 + `/tts` 试听/预热，提供 3 个本地克隆音色 `my_voice` / `my_voice_calm` / `my_voice_bright` 并叠加 3 个 Edge-TTS 音色，与业务网关彻底解耦）。

## 3. 安全契约（SEC-01 / SEC-02）

- **SEC-01**：用户密码保持可逆认证加密存储（带 `password_key_version` 支持未来轮换），满足管理员控制台查看与协助重置需求。
- **SEC-02**：敏感凭据接口一律强制 Fail-Closed `X-Client-Pubkey` 混合信封加密（`RSA-OAEP-2048/SHA-256 + AES-256-GCM`，`enc:v1:...`）；缺公钥返回 `null`，非法/弱公钥返回 `400 INVALID_CLIENT_PUBKEY`。
