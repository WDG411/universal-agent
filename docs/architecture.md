# agent-react 架构文档

## 1. 服务划分（全 Rust 后端 Cargo Workspace）

后端统一收口为单一 Rust Cargo Workspace，零 Go、零 Python 业务层，编译产出 **2 个独立运行二进制**，共享 1 个内部核心库 Crate：

- **`crates/gateway-server`（二进制）**：对外 HTTP/SSE 控制面网关，负责 Auth/RBAC、SEC-01/SEC-02 密码与凭据加密、会话与明文消息管理（无 `RunGate` 写锁，采用原子 CAS 更新合规状态）、模型目录与额度追踪、管理员控制台、Android 发版 Webhook、统一 Redis Streams 断线续传扇出（`Last-Event-ID`）、PostgreSQL Transactional Outbox Relay、RabbitMQ `q.resource.cleanup` 幂等消费者，以及纯标准库生产中间件协议适配器（RESP2 Redis Streams、PostgreSQL/Redis/MinIO/Milvus/RabbitMQ 探活与清理）与统一基础设施层 `infra/`（`ssrf` 出站防 SSRF 校验、`internal_http` 纯 std TCP / HTTPS 策略路由客户端、`smtp` RFC 5322 邮件投递适配器）。
- **`voice-media`（二进制，`:18201`，`MemoryMax=3G`）**：独立 LiveKit WebRTC 实时语音媒体网关，内部拆分 `src/rtc/{mod,registry,room_session,uplink,turn_executor}.rs` + `SignalingBus`，负责 280ms 预滚环形缓冲、零堆分配 RMS/重采样、Silero VAD v5 + 后台流式 **Paraformer**（仅辅助判停与打断确认，不向前端推送 `transcript_partial`）+ 双信号神经判停 `agent-turn-detector.service`（`:18202`，`MemoryMax=1536M`，160ms 超时回退启发式）+ SenseVoiceSmall 句尾精修 + `UtteranceFilter` 滤噪、双阶段柔和打断（`SoftPause` 30ms 淡出 → 150ms 确认 `HardCancel` 或咳嗽恢复 `ResumePlayback`）、首句问候 RAM 预合成快路径（`<10ms` TTFA）、进房/首句并发预热、`voice-prepare` + 持久 HTTP/2 直连上游 LLM SSE + `voice-commit`、CosyVoice2（`:19880`，`MemoryMax=8G`，`COSYVOICE_TOKEN_HOP_LEN=25`）`/ws/tts` 双向流与 `serde_json` 标准 Proto3 oneof JSON（11 下行含 `turn_start` + 4 上行含 `kb_ids`）。与控制面解耦部署，业务发版不中断在线通话。详参 [`docs/voice/architecture.md`](./voice/architecture.md)。
- **`crates/ai-runtime`（共享库 Crate）**：
  - 轻量无锁 Agent Loop（直接落盘明文关系表，支持多轮工具调用与 HITL 挂起恢复）；
  - 语音纯对话推理桥接（编译期 + 运行时双重断言 `voice_rag_enabled = false`，支持毫秒级 `Arc<AtomicBool>` 硬取消、单遍流式 ASR、本地 GPU 多引擎 TTS 网关 `:19880` [默认 Qwen3-TTS，支持热切 CosyVoice3 / CosyVoice2] 双向流式克隆、MinIO+内存声纹特征缓存、4–6 字首包微切分，失败显式报错严禁静默降级）；
  - 文字聊天混合检索 RAG（MinerU 解析、50 字 Contextual Retrieval 上下文前缀、父子切块、Milvus 稠密 + 稀疏原生混合召回 + RRF + Reranker + 页码/段落溯源）；
  - RabbitMQ 后台 Workers（`q.knowledge.ingest`、`q.chat.compliance` 放行 0 写库、`q.memory.extract` 长期记忆提炼与 `<30ms` 召回注入）；
  - 纯标准库生产协议适配器（OpenAI/DashScope SSE 流式客户端、CosyVoice2-0.5B `:19880` 24kHz PCM 流、Milvus REST 混合召回、MinIO S3 声纹存储）与独立零依赖 `json_lite` 编解码模块（O(N) 分块 UTF-8 解析与零中间分配向量序列化）。
- **`contracts/`**：OpenAPI 3.1 与 Protobuf 单一契约真相源。
- **`frontend/`**：React 19 + TypeScript + Tailwind v4 Web 客户端，按需路由懒加载、SEC-02 WebCrypto 本地信封解密、细粒度流式消息渲染与单一 LiveKit WebRTC 语音通话覆盖层。

## 2. 中间件职责边界

- **PostgreSQL**（`deploy/migrations/001_schema.sql`）：业务 7 Schema（`identity`, `chat`, `model_catalog`, `knowledge`, `voice`, `console`, `outbox`）、明文消息/工具/HITL/合规状态表、Transactional Outbox 表。
- **RabbitMQ**：强可靠后台任务（资源清理、知识库入库、合规审核、长期记忆提炼）+ 三级延迟重试 + DLQ。
- **Redis**：统一 **Redis Streams** 实时推送与 `Last-Event-ID` 断线续传 + 热缓存/限流。
- **MinIO**：原始文档、解析断点、克隆音色参考音频与预编码声纹特征、系统模型权重归档。
- **Milvus**：仅服务于文字聊天知识库（稠密 + 稀疏混合检索）与长期记忆，不进入语音链路。
- **实时媒体与外部推理服务**：
  - Host Caddy（`:443`）反代 `/api/*` 至 `gateway-server`（`:18000`）、`/livekit/*` 至 LiveKit SFU（`:7880`，配合 `7881` TCP 与 `50000-50100/udp` 媒体端口）；
  - 独立语音媒体进程 `voice-media`（`127.0.0.1:18201`，`MemoryMax=3G`）；
  - 本地 CPU 双信号神经判停 `agent-turn-detector.service`（`127.0.0.1:18202`，`MemoryMax=1536M`，Smart Turn v3.2 + LiveKit turn-detector v0.4.1-intl）；
  - 本地 GPU `cosyvoice-tts.service`（`127.0.0.1:19880`，`MemoryMax=8G`，`COSYVOICE_TOKEN_HOP_LEN=25`，`/ws/tts` 双向流 + `/tts` 试听/预热，提供 2 个本地克隆音色并叠加 3 个 Edge-TTS 音色，与业务网关彻底解耦）。

## 3. 安全契约（SEC-01 / SEC-02）

- **SEC-01**：用户密码保持可逆认证加密存储（带 `key_version` 支持未来轮换），满足管理员控制台查看与协助重置需求。
- **SEC-02**：敏感凭据接口一律强制 Fail-Closed `X-Client-Pubkey` 混合信封加密（`RSA-OAEP-2048/SHA-256 + AES-256-GCM`，`enc:v1:...`）；缺公钥返回 `null`，非法/弱公钥返回 `400 INVALID_CLIENT_PUBKEY`。
