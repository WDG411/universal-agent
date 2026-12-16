# 模块设计文档 06：实时语音与克隆音色模块（Realtime Voice & Cloned Voices）

- **文档版本**：2026-12-14
- **适用范围**：`crates/voice-media/`（独立二进制，`:18201`）、`crates/gateway-server/src/{domains/chat/http,server/ext,core/config}.rs`、`frontend/src/features/conversations/voice/`、Android 实时语音客户端
- **SSOT 专题文档**：
  - [全链路语音架构与低延迟三机制](../voice/architecture.md)
  - [双端同构 9 态状态机、两阶段打断与双信号判停](../voice/state-machine.md)
  - [对外 HTTP、内部接口与 LiveKit DataChannel 协议](../voice/protocol.md)

---

## 1. 模块定位与架构总览

实时语音模块采用**控制面与媒体面彻底解耦**的全 Rust 生产架构，网关业务发版不中断在线 WebRTC 通话：

1. **控制面（`gateway-server :18000`）**：
   - 管理用户私有克隆音色（`identity.voice_profiles`）与系统音色目录（动态探测 CosyVoice2 `/health` 返回 2 个本地克隆音色 `my_voice` / `my_voice_calm`，叠加 3 个免费 Edge-TTS 音色 `zh-CN-XiaoxiaoNeural` / `zh-CN-YunxiNeural` / `zh-HK-HiuMaanNeural`）。
   - 提供 `/api/voice/sessions`（签发 LiveKit HS256 JWT 并调度 `voice-media` 进房）、`/api/voice/config`、`/api/voice/voices`、`/api/voice/preview`、`/api/voice/delete` 及 Android 离线 ASR 模型下载接口。
   - 提供内部 `/api/chat/voice-prepare`（统一 `PreparedChatTurn` + `VoiceConfig`，支持 `warmup: true` 无副作用预热）与 `/api/chat/voice-commit`（失败返 `500`，首轮自动生成会话标题）。
2. **独立实时媒体引擎（`voice-media :18201`，`MemoryMax=3G`）**：
   - 模块化拆分于 `crates/voice-media/src/rtc/{mod.rs,registry.rs,room_session.rs,uplink.rs,turn_executor.rs}` + `SignalingBus`（已彻底移除旧 `session.rs`、`livekit_bridge.rs`、`rtc_engine.rs`）。
   - **ASR 与判停链路**：Silero VAD v5（`min_silence_duration=0.10`，`ONSET_CONFIRM_MS=60ms`，`MIN_SPEECH_MS=120ms`，`SHORT_NOISE_DISCARD_MS=250ms`）+ 后台流式 **Paraformer**（仅辅助判停与打断确认，**不向前端推送 `transcript_partial` 草稿**）+ 双信号神经判停 `agent-turn-detector.service`（`127.0.0.1:18202`，`MemoryMax=1536M`，Smart Turn v3.2 + LiveKit turn-detector v0.4.1-intl，160ms 超时回退启发式）+ **SenseVoiceSmall** 句尾精修 + `UtteranceFilter` 滤噪。
   - **低延迟推理与播报**：首句问候 RAM 预合成快路径（`<10ms` TTFA）+ 进房/首句并发预热 + 持久 HTTP/2 直连上游 LLM SSE + 本地 GPU 多引擎 TTS 网关（`cosyvoice-tts.service` `:19880`，`MemoryMax=8G`，默认 Qwen3-TTS 原生双工流，支持热切 CosyVoice3 / CosyVoice2）`/ws/tts` 双向流原生 24kHz mono s16le PCM + 20ms WebRTC Pacer。
3. **双端同构状态机（Web & Android）**：
   - 统一 9 态 FSM（`off > connecting > reconnecting > muted > checking_barge_in > speaking > thinking > listening_active > listening_idle`）+ `VoiceTurnGate` 防打断串帧 + 服务端 `VadState` 为唯一 `userSpeaking` 真相源。
   - 协议采用 `serde_json` 标准 Proto3 oneof JSON（`contracts/proto/agent/v2/voice_signaling.proto`），覆盖 **11 种下行事件**（含 `turn_start`）与 **4 种上行指令**（含 `kb_ids`）。

---

## 2. 不可逾越的设计红线

- **语音模式严禁 RAG 与记忆注入**：实时语音热路径强制 `VOICE_RAG_ENABLED = false`，走 `voice_fast`（`force_disable_thinking=true`，`chitchat` 角色绑定），不检索 Milvus、不注入长期记忆、不挂载工具调用。
- **严禁静默跨音色 / 跨引擎回退**：所选音色缺失或 CosyVoice2（`:19880`）不可用时必须显式报错并通过 DataChannel `error` 上报，禁止静默切换音色。
- **不向前端推实时草稿字幕**：后台流式 Paraformer 仅服务于判停与打断确认，前端用户气泡仅展示 SenseVoiceSmall 精修并通过 `UtteranceFilter` 的最终文本 `transcript_final`。
- **严禁 `voice-commit` 静默吞错**：助手回复落库失败必须返回 HTTP `500`。

---

## 3. 存储与跨模块边界

- **PostgreSQL**：
  - `identity.voice_profiles`：用户私有克隆音色元数据（`id`, `user_id`, `model_id`, `name`, `upstream_voice_id`, `ref_audio_uri`, `speaker_embedding_uri`, `status`）。
  - `conversation.messages`：经 `/api/chat/voice-prepare`（`user` 消息）与 `/api/chat/voice-commit`（`assistant` 消息及问候快路径 `user` 消息）异步持久化，保持与文字会话历史一致。
- **MinIO**：`voice-prompts` / `voice-models` 桶存储克隆参考音频与声纹特征，`system/*` 前缀受 GC 白名单保护。
- **Milvus**：**禁止访问**（与 `05-knowledge` 及 `memory` 彻底隔离）。
- **跨模块依赖**：仅依赖 `09-infra-and-reliability`、`01-auth`、`02-models`、`03-conversations`，严禁反向依赖 `05-knowledge` 或长期记忆模块。

---

## 4. 详细设计索引

| 主题 | 文档链接 | 涵盖内容 |
| :--- | :--- | :--- |
| 架构与低延迟优化 | [`docs/voice/architecture.md`](../voice/architecture.md) | 拓扑图、端到端时序图、`src/rtc/*` 模块职责、问候快路径/并发预热/HTTP2 直连、资源配额与禁 RAG 红线 |
| 状态机与算法细节 | [`docs/voice/state-machine.md`](../voice/state-machine.md) | 9 态 FSM 图、`VoiceTurnGate`、30ms/150ms 两阶段打断、`UtteranceFilter`、短噪声回落与双信号神经判停决策表 |
| 接口与信令协议 | [`docs/voice/protocol.md`](../voice/protocol.md) | `/api/voice/*`、`/api/chat/voice-{prepare,commit}`、`:18201`、`:18202/v1/turn-predict`、`:19880/{tts,ws/tts}` 与 11+4 DataChannel JSON 规范 |
