# agent-react v2

面向极致交互体验重建的通用 AI 与实时语音工作台（Phase 0 目录骨架已切换，按 Phase 1–5 逐步落地）。

## 目录结构

```text
contracts/       # OpenAPI 3.1 + Protobuf 单一契约真相源
gateway/         # Go 控制面网关（Auth/RBAC、会话、控制台、SSE/Redis Streams、Outbox Relay、MQ 资源清理）
voice-media/     # Rust 独立 LiveKit WebRTC 媒体网关（20ms 音频帧、Silero VAD + Turn Detection、双阶段柔和打断）
ai-engine/       # Python AI 编排与 GPU 推理服务（去 LangGraph 轻量循环、CosyVoice2-0.5B 免费克隆、文字混合检索 RAG）
frontend/        # React + TypeScript + Vite Web 客户端
deploy/          # 中间件编排（PostgreSQL / Redis / MinIO / Milvus / RabbitMQ / LiveKit）
scripts/         # 本地验证（verify.py）与 Gitee MCP 发版工具（gitee_mcp.py）
docs/            # 架构文档（architecture.md）与对外发布契约（deploy-contract.md）
```

## 核心设计红线

- **5 大中间件固定**：PostgreSQL、Redis、MinIO、Milvus、RabbitMQ（外加 LiveKit SFU）。
- **语音链路**：纯对话（不走知识库/RAG）、低延迟（目标 520–760ms）、全自托管免费、高拟真克隆音色（CosyVoice2-0.5B 双向流式 + 声纹特征缓存，零静默跨音色降级）。
- **安全红线**：保留 SEC-01（可逆 `AES-256-GCM` 用户密码存储，支持管理员查看与协助重置）与 SEC-02（Fail-Closed `X-Client-Pubkey` 混合信封加密）。

## 本地一键验证

```bash
make verify
# 或分模块：
# python3 scripts/verify.py {contracts|gateway|voice|ai|frontend|all}
```
