# agent-react

面向极致交互体验的通用 AI 与实时语音工作台（全 Rust 后端 Cargo Workspace + React/TypeScript Web 前端 + Android 原生客户端）。

## 目录结构

```text
Cargo.toml                # 全 Rust 后端 Cargo Workspace（产出 gateway-server 与 voice-media 两个独立二进制）
crates/
  gateway-server/         # Rust 控制面网关二进制（Auth/RBAC、SEC-01/SEC-02、会话、控制台、Redis Streams、Outbox Relay、MQ 清理、infra/{ssrf,internal_http,smtp} 与生产网络适配器）
  ai-runtime/             # Rust 共享核心库（轻量无锁 Agent Loop、纯对话语音桥接、CosyVoice2-0.5B 克隆微切分、文字混合检索 RAG、RabbitMQ Workers、json_lite 与生产 HTTP/SSE 适配器）
voice-media/              # Rust 独立 LiveKit WebRTC 语音媒体引擎二进制（280ms 预滚、Silero VAD + 语义 Turn Detection、双阶段柔和打断、24kHz PCM）
contracts/                # OpenAPI 3.1 + Protobuf 单一契约真相源
frontend/                 # React 19 + TypeScript + Tailwind v4 Web 客户端（SEC-02 WebCrypto 信封解密与 LiveKit 语音覆盖层）
deploy/                   # PostgreSQL 7-Schema 迁移（001_schema.sql）与 5 大中间件编排（docker-compose.yml）
scripts/                  # 本地统一验证（verify.py）与 Gitee MCP 发版工具（gitee_mcp.py）
docs/                     # 架构文档（architecture.md）与对外发布契约（deploy-contract.md）
```

## 核心设计红线

- **5 大中间件固定**：PostgreSQL、Redis、MinIO、Milvus、RabbitMQ（外加 LiveKit SFU 与独立 GPU `cosyvoice-tts.service :19880`）。
- **全 Rust 后端，零 Go / 零 Python 业务层**：统一类型系统与内存安全，业务网关与语音媒体进程独立部署，业务发版不中断在线通话。
- **语音链路**：纯对话（不走知识库/RAG，`voice_rag_enabled = false`）、低延迟（目标 520–760ms）、全自托管免费、高拟真克隆音色（CosyVoice2-0.5B 双向流式 + 声纹特征缓存 + 4–6 字首包微切分 + 原生 24kHz mono s16le PCM，零静默跨音色降级）。
- **安全红线**：保留 SEC-01（可逆认证加密用户密码存储，支持管理员控制台查看与协助重置）与 SEC-02（Fail-Closed `X-Client-Pubkey` 混合信封加密）。

## 本地一键验证

```bash
make verify
# 或分模块：
# python3 scripts/verify.py {contracts|rust|frontend|all}
```
