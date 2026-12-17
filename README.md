# agent-react

面向极致交互体验的通用 AI 与实时语音工作台（全 Rust 后端 Cargo Workspace + React/TypeScript Web 前端 + Android 原生客户端）。

## 目录结构

```text
Cargo.toml                # 全 Rust 后端 Cargo Workspace（产出 gateway-server、voice-media、pstn-bridge 三个独立二进制）
crates/
  gateway-server/         # Rust 控制面网关二进制（:18000，core/、infra/、domains/{auth,chat,knowledge,models,pstn,updates,voice,console}/、server/ 四层分域）
  ai-runtime/             # Rust 共享核心库（对话路由状态图 graph/ 与上下文预算裁剪 context.rs）
  voice-media/            # Rust 独立 LiveKit WebRTC 语音媒体引擎（:18201，MemoryMax=3G；rtc/*、Silero VAD v5 + Paraformer + 双信号神经判停 :18202 + SenseVoiceSmall、两阶段打断、直连 LLM HTTP/2 SSE、本地 GPU /ws/tts 双向流）
  pstn-bridge/            # Rust PSTN 代打电话三方房间桥接网关（:18203，MemoryMax=256M；BlueZ HFP-HF / Mock 驱动、WebRTC AEC3/NS/HPF/AGC 与多相重采样、未接通静音门控、接通后 16kHz 单声道录音）
contracts/                # OpenAPI 3.1 + Protobuf（含 voice_signaling.proto）单一契约真相源
frontend/                 # React 19 + TypeScript + Tailwind v4 Web 客户端（SEC-02 WebCrypto 信封解密与双端同构 9 态语音 FSM + VoiceTurnGate）
deploy/                   # PostgreSQL 7-Schema 38-表基线（001_schema.sql）与 5 大中间件编排（docker-compose.yml）
docs/                     # 架构文档（architecture.md / architecture-design.md）、语音与 PSTN SSOT（voice/{architecture,state-machine,protocol,pstn-design}.md）、模块文档（modules/*）与发布契约（deploy-contract.md）
Makefile                  # 标准化本地只读验证目标（直接调用 protoc / cargo / npm 原生命令）
```

## 核心设计红线

- **5 大中间件固定**：PostgreSQL 16、Redis 7、MinIO、Milvus、RabbitMQ（外加 LiveKit SFU `:7880`/`7881` TCP/`50000-50100/udp`、独立媒体进程 `voice-media :18201`、PSTN 电话桥接 `pstn-bridge :18203`、双信号神经判停 `agent-turn-detector :18202` 与本地 GPU 多引擎 TTS 网关 `cosyvoice-tts.service :19880`，均仅绑定 `127.0.0.1`，由 Host Caddy `:443` 反代 `/api/*` 与 `/livekit/*`）。
- **全 Rust 后端，零 Go / 零 Python 业务层**：统一类型系统与内存安全，业务网关（`:18000`）、语音媒体进程（`:18201`）与电话桥接（`:18203`）独立部署，业务发版不中断在线通话。
- **语音与 PSTN 链路**：纯对话（默认禁 RAG/记忆隔离，`voice_rag_enabled = false`）、首句问候 RAM 预合成快路径（`<10ms` TTFA）+ 进房/首句并发预热 + 持久 HTTP/2 直连上游 LLM SSE、后台流式 Paraformer（仅辅助判停与打断，不推 `transcript_partial`）+ 双信号神经判停（`:18202`，`MemoryMax=1536M`）+ SenseVoiceSmall 句尾精修、本地 GPU 多引擎 TTS 网关（`cosyvoice-tts.service` `:19880`，`MemoryMax=8G`，默认 `Qwen3-TTS` 原生双工流并支持热切 `CosyVoice3` / `CosyVoice2`，`/ws/tts` 双向流原生 24kHz PCM，3 个本地克隆音色 + 3 个 Edge-TTS 音色，零静默跨音色降级）；PSTN 代打电话通过独立 LiveKit 三方房间闭环并强制人工确认（HITL）。
- **安全红线**：保留 SEC-01（可逆认证加密用户密码存储，支持管理员控制台查看与协助重置）与 SEC-02（Fail-Closed `X-Client-Pubkey` 混合信封加密）。

## 本地校验（原生命令 / Makefile）

```bash
make verify
# 或直接运行各模块原生命令：
# RUSTFLAGS="-D warnings" cargo test --workspace
# (cd frontend && npx tsc -b && npx eslint src && npm test -- --run)
```
