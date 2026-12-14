# agent-react

面向极致交互体验的通用 AI 与实时语音工作台（全 Rust 后端 Cargo Workspace + React/TypeScript Web 前端 + Android 原生客户端）。

## 目录结构

```text
Cargo.toml                # 全 Rust 后端 Cargo Workspace（产出 gateway-server 与 voice-media 两个独立二进制）
crates/
  gateway-server/         # Rust 控制面网关二进制（Auth/RBAC、SEC-01/SEC-02、会话、控制台、Redis Streams、Outbox Relay、MQ 清理、infra/{ssrf,internal_http,smtp} 与生产网络适配器）
  ai-runtime/             # Rust 共享核心库（轻量无锁 Agent Loop、纯对话语音桥接、CosyVoice2-0.5B 克隆微切分、文字混合检索 RAG、RabbitMQ Workers、json_lite 与生产 HTTP/SSE 适配器）
voice-media/              # Rust 独立 LiveKit WebRTC 语音媒体引擎（:18201，MemoryMax=3G；src/rtc/*、Silero VAD v5 + Paraformer + 双信号神经判停 :18202 + SenseVoiceSmall、两阶段打断、直连 LLM HTTP/2 SSE、CosyVoice2 /ws/tts 双向流）
contracts/                # OpenAPI 3.1 + Protobuf（含 voice_signaling.proto）单一契约真相源
frontend/                 # React 19 + TypeScript + Tailwind v4 Web 客户端（SEC-02 WebCrypto 信封解密与双端同构 9 态语音 FSM + VoiceTurnGate）
deploy/                   # PostgreSQL 7-Schema 迁移（001_schema.sql）与 5 大中间件编排（docker-compose.yml）
scripts/                  # 本地统一验证（verify.py）与 Gitee MCP 发版工具（gitee_mcp.py）
docs/                     # 架构文档（architecture.md / architecture-design.md）、语音 SSOT（voice/{architecture,state-machine,protocol}.md）、模块文档（modules/*）与发布契约（deploy-contract.md）
```

## 核心设计红线

- **5 大中间件固定**：PostgreSQL、Redis、MinIO、Milvus、RabbitMQ（外加 LiveKit SFU `:7880`/`50000-50100/udp`、独立媒体进程 `voice-media :18201`、`agent-turn-detector :18202` 与本地 GPU `cosyvoice-tts.service :19880`，均仅绑定 `127.0.0.1`，由 Host Caddy `:443` 反代 `/api/*` 与 `/livekit/*`）。
- **全 Rust 后端，零 Go / 零 Python 业务层**：统一类型系统与内存安全，业务网关（`:18000`）与语音媒体进程（`:18201`）独立部署，业务发版不中断在线通话。
- **语音链路**：纯对话（禁 RAG/记忆隔离，`voice_rag_enabled = false`）、首句问候 RAM 预合成快路径（`<10ms` TTFA）+ 进房/首句并发预热 + 持久 HTTP/2 直连上游 LLM SSE、后台流式 Paraformer（仅辅助判停与打断，不推 `transcript_partial`）+ 双信号神经判停（`:18202`，`MemoryMax=1536M`）+ SenseVoiceSmall 句尾精修、CosyVoice2-0.5B（`:19880`，`MemoryMax=8G`，`COSYVOICE_TOKEN_HOP_LEN=25`，`/ws/tts` 双向流原生 24kHz PCM，2 个本地克隆音色 + 3 个 Edge-TTS 音色，零静默跨音色降级）。
- **安全红线**：保留 SEC-01（可逆认证加密用户密码存储，支持管理员控制台查看与协助重置）与 SEC-02（Fail-Closed `X-Client-Pubkey` 混合信封加密）。

## 本地一键验证

```bash
make verify
# 或分模块：
# python3 scripts/verify.py {contracts|rust|frontend|all}
```
