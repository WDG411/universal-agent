# agent-react v2 架构文档

## 1. 服务划分

- **`gateway/`（Go）**：对外 HTTP/SSE 控制面、Auth/RBAC、会话/控制台/模型目录/Android 发版、Redis Streams 断线续传扇出、PostgreSQL Outbox Relay、RabbitMQ `q.resource.cleanup` 消费者。
- **`voice-media/`（Rust）**：独立 LiveKit WebRTC 媒体网关，20ms 音频帧调度、ONNX Silero VAD + 语义 Turn Detection、双阶段柔和打断（SoftPause 30ms 淡出 → 150ms 确认 HardCancel 或 ResumePlayback）、原生 24kHz PCM 推送。业务发版不中断在线通话。
- **`ai-engine/`（Python + CUDA/TRT）**：自研轻量异步 Agent Loop（明文 PostgreSQL 消息表，无 LangGraph Checkpoint 锁）、语音纯对话直通（无 RAG）、CosyVoice2-0.5B 免费克隆双向流式 TTS（声纹特征预编码缓存 + 4–6 字微切分，严禁静默跨音色降级）、RabbitMQ `q.knowledge.ingest`（Contextual Retrieval + Milvus 稠密/稀疏混合检索）、`q.chat.compliance`、`q.memory.extract`。
- **`contracts/`**：OpenAPI 3.1 与 Protobuf 单一契约真相源。

## 2. 中间件职责边界

- **PostgreSQL**：业务 7 Schema、明文消息/工具/HITL/合规状态表、Transactional Outbox 表。
- **RabbitMQ**：强可靠后台任务（资源清理、知识库入库、合规审核、长期记忆提炼）+ 三级延迟重试 + DLQ。
- **Redis**：统一 **Redis Streams** 实时推送与 `Last-Event-ID` 断线续传 + 热缓存/限流。
- **MinIO**：原始文档、解析断点、克隆音色参考音频与预编码声纹特征、系统模型权重归档。
- **Milvus**：仅服务于文字聊天知识库（稠密 + 稀疏混合检索）与长期记忆，不进入语音链路。

## 3. 安全契约（SEC-01 / SEC-02）

- **SEC-01**：用户密码保持可逆 `AES-256-GCM` 存储（带 `key_version` 支持未来轮换），满足管理员控制台查看与协助重置需求。
- **SEC-02**：敏感凭据接口一律强制 Fail-Closed `X-Client-Pubkey` 混合信封加密（`RSA-OAEP-2048/SHA-256 + AES-256-GCM`，`enc:v1:...`）；缺公钥返回 `null`，非法/弱公钥返回 `400 INVALID_CLIENT_PUBKEY`。
