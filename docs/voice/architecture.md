# 实时语音全链路架构（SSOT）

> **权威基线**：`crates/voice-media/src/rtc/*`、`crates/gateway-server/src/{domains/chat/http/*,server/ext/*,core/config.rs}`、`contracts/proto/agent/v2/voice_signaling.proto`  
> **配套专题**：[状态机与打断/判停规范](./state-machine.md) · [语音通信协议规范](./protocol.md) · [PSTN 代打电话三方房间规范](./pstn-design.md) · [语音模块总览](../modules/06-voice.md)

---

## 1. 全链路拓扑与进程资源边界

实时语音链路采用**控制面与媒体面彻底解耦**的多进程架构：`gateway-server` 升级或重启不中断在线 LiveKit WebRTC 语音通话。除公网 TLS 入口 Caddy `:443` 外，所有内部服务严格绑定 `127.0.0.1` 回环地址。

```mermaid
flowchart LR
    subgraph Clients["客户端（双端同构 9 态 FSM + VoiceTurnGate）"]
        Web["Web (React 19 + livekit-client)"]
        Android["Android 原生语音客户端"]
    end

    Caddy["Host Caddy (:443 HTTPS/WSS)<br/>反代 /api/* -> :18000<br/>反代 /livekit/* -> :7880"]

    subgraph MediaPlane["媒体面与本地语音推理（宿主机 systemd --user）"]
        LK["agent-react-livekit.service<br/>LiveKit SFU<br/>127.0.0.1:7880 · 7881 TCP<br/>50000-50100/udp"]
        VM["agent-react-voice-media.service<br/>Rust voice-media (127.0.0.1:18201)<br/>MemoryMax=3G<br/>Silero VAD v5 + Paraformer + SenseVoiceSmall"]
        TD["agent-turn-detector.service<br/>双信号神经判停 (127.0.0.1:18202)<br/>MemoryMax=1536M<br/>Smart Turn v3.2 + LiveKit turn-detector v0.4.1-intl"]
        TTS["cosyvoice-tts.service<br/>多引擎 GPU TTS 网关 (127.0.0.1:19880)<br/>MemoryMax=8G · Qwen3-TTS / CosyVoice3 / CosyVoice2<br/>/ws/tts 双向流 · /tts 试听/预热"]
    end

    subgraph ControlPlane["控制面与上游 LLM"]
        GW["agent-react-gateway.service<br/>Rust gateway-server (127.0.0.1:18000)<br/>MemoryMax=1536M<br/>/api/voice/* · /api/chat/voice-{prepare,commit}"]
        LLM["上游 LLM Provider<br/>持久 HTTP/2 SSE 直连"]
    end

    Web -->|"HTTPS /api/* & WSS /livekit/*"| Caddy
    Android -->|"HTTPS /api/* & WSS /livekit/*"| Caddy
    Caddy -->|"反代 /api/*"| GW
    Caddy -->|"反代 /livekit/*"| LK

    GW -->|"POST /v1/sessions/join|leave (:18201)"| VM
    VM <-->|"WebRTC 16k 上行 / 24k 下行 + DataChannel"| LK
    VM -->|"POST /v1/turn-predict (160ms 超时)"| TD
    VM -->|"POST /api/chat/voice-prepare (含 warmup)"| GW
    VM -->|"持久 HTTP/2 SSE 直连"| LLM
    VM -->|"POST /api/chat/voice-commit (异步落库)"| GW
    VM <-->|"WS /ws/tts 双向流 / POST /tts"| TTS
    GW -->|"GET /health · POST /tts 试听"| TTS
```

### 宿主机语音相关服务与资源配额

| 服务单元 | 监听地址与端口 | 资源配额 (`MemoryMax`) | 核心职责 |
| :--- | :--- | :---: | :--- |
| `caddy.service` | `:443`（公网 HTTPS/WSS） | 系统托管 | TLS 终结、`/api/*` 反代至 `:18000`、`/livekit/*` WebSocket 反代至 `:7880` |
| `agent-react-gateway.service` | `127.0.0.1:18000` | `1536M` | 鉴权、音色目录、LiveKit JWT 签发、`voice-prepare`（路由/历史裁剪/鉴权）、`voice-commit`（持久化与首轮自动标题） |
| `agent-react-livekit.service` | `127.0.0.1:7880`（HTTP/WS）<br/>`7881`（TCP）<br/>`50000-50100/udp`（媒体） | 系统托管 | WebRTC SFU 媒体路由与可靠 DataChannel 转发 |
| `agent-react-voice-media.service` | `127.0.0.1:18201` | `3G` | Rust 全双工媒体引擎：Silero VAD v5 + Paraformer + SenseVoiceSmall、两阶段打断、直连 LLM HTTP/2 SSE、双向流 TTS 与 20ms WebRTC Pacer |
| `agent-turn-detector.service` | `127.0.0.1:18202` | `1536M` | CPU ONNX 双信号语义/韵律判停融合服务（Smart Turn v3.2 + LiveKit turn-detector v0.4.1-intl） |
| `cosyvoice-tts.service` | `127.0.0.1:19880` | `8G` | 本地 GPU 多引擎 TTS 网关（默认 Qwen3-TTS，支持热切 CosyVoice3 / CosyVoice2），提供 `/ws/tts` 双向流与 `/tts` 试听/预热 |
| `agent-react-pstn-bridge.service` | `127.0.0.1:18203` | `256M`（`MemoryHigh=128M`） | Rust PSTN 三方电话桥接网关（`BluezHfpDriver` / 预留 `UsbVoLteModemDriver` / `MockPstnDriver`），负责硬件信令、WebRTC AEC3/NS/HPF/AGC 与 8kHz↔16kHz 重采样桥接、未接通门控与终态归档回调 |

---

## 2. `voice-media` 模块化代码结构

原单体 `rtc_engine.rs`、`session.rs` 与 `livekit_bridge.rs` 已彻底移除并重构为职责清晰的模块化结构：

```text
crates/voice-media/src/
├── main.rs                 # 启动入口（分发 --check / --serve / --replay）
├── cli.rs                  # CLI 参数解析与离线 WAV 回放报告输出
├── bootstrap.rs            # 启动自检与 ONNX 语音组件加载（Silero/TEN-VAD、GTCRN、Paraformer、SenseVoice）
├── http_server.rs          # 内部控制面 HTTP (:18201)：/healthz、/readyz、/v1/sessions/*、/v1/asr/transcribe
├── signaling.rs            # serde_json 标准 Proto3 oneof JSON（13 下行事件 + 9 上行指令）
├── control_tags.rs         # PSTN 流式 LLM 控制标签拦截器（[DTMF:X] / [END_CALL] / [END_CALL:<reason>]）
├── pstn_policy.rs          # 驱动无关 PSTN 单调生命周期门控（Unanswered->Active->Ended）与运营商失败播报识别
├── rtc/
│   ├── mod.rs              # SignalingBus（Arc<Room> + AtomicU64 单调序号发布总线，零循环依赖）
│   ├── registry.rs         # VoiceEngine / VoiceEngineConfig / RAII 会话注册表 / 并发预热调度
│   ├── room_session.rs     # LiveKit 房间生命周期、600s 空闲超时、24kHz 下行音轨发布与上行订阅
│   ├── uplink.rs           # 16kHz 上行主循环：事件分发、双阶段打断、附和词吞咽与 PSTN 门控
│   ├── uplink_asr.rs       # 独立 OS 线程 ONNX VAD/ASR 工作线程与 BargeInEpisode 时间轴追踪
│   ├── turn_executor/      # 严格串行回合执行器：mod.rs（队列调度）、settlement.rs（打断截断与落库决策）、runners.rs（问候快路径/直读开场白/LLM->TTS）、tests.rs
│   └── turn_tts.rs         # 本地 GPU TTS 双向流与 Edge-TTS 播报执行子模块
├── rtc_control.rs          # 客户端 9 种 DataChannel 控制指令分发与 MutableSessionState
├── asr_pipeline/           # mod.rs（TurnAsrPipeline: Dual/Zipformer/SenseVoice）+ filter.rs（UtteranceFilter）+ tests.rs
├── denoiser.rs             # 可选 GTCRN 在线语音降噪封装（VadOnly / Full）
├── vad_silero.rs           # Silero VAD v5 / 可选 TEN-VAD (Sherpa ONNX C-API，min_silence_duration=0.10)
├── asr_streaming.rs        # 后台流式 Paraformer/Zipformer（仅辅助判停与打断确认，不推草稿字幕）
├── asr_sensevoice.rs       # SenseVoiceSmall 离线句尾精修与 /v1/asr/transcribe 独立语音转写
├── turn.rs                 # BargeInController（30ms SoftPause / 150ms HardCancel / ResumePlayback）与附和词识别
├── turn_detector.rs        # DualTurnDetectorClient（:18202/v1/turn-predict，透传历史上下文与概率分档，160ms 超时回退启发式）
├── truncation.rs           # 打断后按实际已播报音频比例精确截断助手上下文
├── timeline.rs             # 结构化 JSONL 帧/轮次/打断时间轴观测记录
├── replay.rs               # 离线 WAV 注入回放与多配置对比基准引擎
├── greeting.rs             # GreetingCache（启动预合成 24kHz PCM 问候语，RAM <10ms TTFA）
├── llm_client/             # voice-prepare -> 持久 HTTP/2 直连上游 LLM SSE -> voice-commit
├── tts_client.rs           # /ws/tts 双向流 + Edge-TTS (MP3->ffmpeg) + PcmByteDecoder
├── playback.rs             # 线程安全 24kHz PCM 队列 + 20ms (480 样本 / 960B) WebRTC Pacer + 轮次播报采样计数
├── audio.rs                # 零堆分配 RMS、280ms Pre-roll 环形缓冲、16k<->24k 重采样、30ms 淡入淡出
└── sherpa_ffi.rs           # libloading 动态加载 libsherpa-onnx-c-api.so
```

---

## 3. 端到端语音交互时序

```mermaid
sequenceDiagram
    autonumber
    participant C as Web / Android 客户端
    participant GW as gateway-server (:18000)
    participant LK as LiveKit SFU (:7880)
    participant VM as voice-media (:18201)
    participant TD as turn-detector (:18202)
    participant LLM as 上游 LLM (HTTP/2)
    participant TTS as 本地 GPU TTS 网关 (:19880)

    C->>GW: POST /api/voice/sessions (voice_id, speed, conversation_id)
    GW->>VM: POST /v1/sessions/join (room_name, agent_token, user_jwt)
    GW-->>C: 200 { session_id, livekit_url, token, room_name, output_sample_rate: 24000 }

    par 进房与并发预热
        VM->>LK: Room::connect + 发布 24kHz 音轨
        C->>LK: Room::connect + 发布 16kHz 麦克风音轨
        VM->>GW: POST /api/chat/voice-prepare (warmup: true)
        VM->>LLM: 预热 HTTP/2 长连接与前缀缓存
        VM->>TTS: POST /tts 短文本预热 GPU
    end

    VM-->>C: DataChannel: session_ready
    C->>VM: DataChannel: session_start (thread_id, voice_id, speed, models, kb_ids)

    Note over C,VM: 用户开始说话（16kHz 上行 PCM）
    VM-->>C: DataChannel: vad_state { speaking: true, amplitude, turn_complete_prob: 0 }
    Note over VM: Silero VAD v5 + 后台流式 Paraformer（不推 transcript_partial）
    VM->>TD: POST /v1/turn-predict (transcript, recent_pcm_16k, silence_ms)
    TD-->>VM: { probability, complete: true, mode: "dual" }
    Note over VM: SenseVoiceSmall 句尾精修 + UtteranceFilter 滤噪
    VM-->>C: DataChannel: transcript_final { turn_id, text }
    VM-->>C: DataChannel: turn_start { turn_id }

    alt 首轮纯问候且命中 GreetingCache (speed ≈ 1.0)
        Note over VM: 直接从 RAM 推送预合成 24kHz PCM (<10ms TTFA)
        VM-->>C: DataChannel: assistant_token + 24kHz 音频流
        VM->>GW: 异步 POST /api/chat/voice-commit + 再次触发并发预热
    else 常规对话轮次
        VM->>GW: POST /api/chat/voice-prepare (鉴权/路由/历史裁剪/落库 user 消息)
        GW-->>VM: 200 { url, api_key, payload_json, model_id }
        par 持久 HTTP/2 SSE + 双向流 TTS
            VM->>LLM: POST chat/completions (HTTP/2 keep-alive SSE)
            LLM-->>VM: SSE delta token
            VM-->>C: DataChannel: assistant_token { turn_id, text }
            VM->>TTS: WS /ws/tts 发送 { "text": delta }
            TTS-->>VM: 二进制 24kHz s16le PCM 块
            VM-->>LK: 20ms Pacer 推送 24kHz 音轨
        end
        VM->>TTS: WS /ws/tts 发送 { "eof": true }（保持连接等尾包排空）
        VM->>GW: 异步 POST /api/chat/voice-commit (落库 assistant 消息 + 首轮自动标题)
    end

    VM-->>C: DataChannel: turn_done { turn_id, ttfa_ms, e2e_ms }
```

---

## 4. 低延迟三核心机制

### 4.1 首句问候 RAM 预合成快路径（`<10ms` TTFA）
- **启动后台预热**：`voice-media` 启动时调用 `GreetingCache::spawn_prewarm()`，为默认克隆音色（`my_voice`、`my_voice_calm`、`my_voice_bright`）预先合成自然问候回复的 24kHz mono s16le PCM 缓存至内存。
- **命中条件**：仅在会话内**首个有效用户轮次**（`is_first_valid_turn == true`）、用户文本通过 `is_pure_greeting()` 匹配纯短问候（长度 `<= 16` 字符且不含实质问题，自动剥离语气助词如“你好啊”→“你好”）、语速接近 `1.0`（`|speed - 1.0| <= 0.08`）且路由为本地 GPU 克隆音色（`local:cosyvoice2:*`）时触发。
- **执行链路**：直接将 RAM 中 24kHz PCM 写入 `PlaybackBuffer`（TTFA `<10ms`），同时下发 `assistant_token`，后台异步调用 `/api/chat/voice-commit` 持久化 `user_text` 与 `assistant_text`，并在提交后立即触发一次并发预热以加速第 2 轮实质对话。

### 4.2 进房与首句并发预热（无副作用）
- **触发时机**：
  1. `room_session.rs` 完成 `Room::connect` 与本地音轨发布后立即触发（`reason = "room_join"`）；
  2. 首句问候快路径落库后再次触发（`reason = "greeting_fast_path"`）。
- **无副作用 `warmup: true`**：`voice-media` 携带 `{"warmup": true}` 调用 `gateway-server` 的 `POST /api/chat/voice-prepare`。网关进入 `TurnPersistMode::DryRunWarmup`：共享完整的鉴权、路由图、模型解析与语音历史裁剪逻辑，但**不写入任何数据库消息**，以合成短输入 `"hi"` 生成探测载荷。
- **双端并发预热**：`voice-media` 并发执行（a）向上游 LLM 发起短探测请求预热 HTTP/2 TLS 连接池与前缀缓存；（b）向本地 GPU TTS 网关 `:19880/tts` 发起短文本预热激活 GPU 推理图。

### 4.3 `voice-prepare` + 上游 LLM 持久 HTTP/2 直连 + `voice-commit`
- **消除中间代理跳转**：常规轮次中，`voice-media` 先调用本地 `gateway-server` 的 `POST /api/chat/voice-prepare` 完成 JWT 鉴权、路由判定、模型密钥解析、语音历史裁剪与 `user` 消息落库，获取 `PreparedChatTurn`（包含上游 `url`、`api_key`、`payload_json`、`model_id`）。
- **持久 HTTP/2 SSE**：`voice-media` 使用进程内复用的 HTTP/2 Keep-Alive 连接池直连上游 LLM 流式接口，省去网关逐包转发和重复 TLS 握手开销；收到的原始文本 delta 直接推入本地 GPU TTS 网关 `/ws/tts` 双向 WebSocket（跳过机械客户端分句，仅在 Edge-TTS 路由下启用 `ClauseSplitter`）。
- **严格失败感知的 `voice-commit`**：轮次结束后异步调用 `POST /api/chat/voice-commit` 落库 `assistant_text`、记录 Token 额度，并在首轮会话仍为默认标题时触发自动标题生成；数据库写入失败时严格返回 HTTP `500`，绝不静默吞错。

---

## 5. 音色目录与语音红线

### 5.1 系统音色与推理路由
- **3 个本地 GPU 克隆音色（`cosyvoice-tts.service` `:19880`，默认 Qwen3-TTS 原生双工流，支持控制台热切 CosyVoice3 / CosyVoice2）**：
  - `local:cosyvoice2:my_voice`（专属音色 · 自然对话）
  - `local:cosyvoice2:my_voice_calm`（专属音色 · 舒缓讲述）
  - `local:cosyvoice2:my_voice_bright`（专属音色 · 明亮清晰）
  - 走 `/ws/tts` 双向 WebSocket 流式合成，输出原生 `24000 Hz / 1 ch / s16le PCM`。
- **3 个免费 Edge-TTS 系统音色**：
  - `local:edge-tts:zh-CN-XiaoxiaoNeural`（晓晓）
  - `local:edge-tts:zh-CN-YunxiNeural`（云希）
  - `local:edge-tts:zh-HK-HiuMaanNeural`（晓曼·粤语）
  - 经 `ClauseSplitter` 分句调用 `/tts`，由 `ffmpeg` 解码重采样为 24kHz mono s16le PCM。
- **严禁静默跨音色/跨引擎回退**：所选音色不可用或后端异常时必须显式通过 DataChannel `error` 上报，绝不自动切换至其他音色或引擎。

### 5.2 语音禁 RAG 与记忆隔离红线
- **编译期 + 运行时双重隔离**：实时语音热路径严格执行 `VOICE_RAG_ENABLED = false`，不检索 Milvus 知识库、不注入 `memory` Schema 长期记忆、不挂载工具调用（`EmptyVoiceToolset`）。
- **网关语音快路径路由**：`gateway-server` 在 `voice-prepare` 中强制使用 `voice_fast` 路径（`force_disable_thinking = true`，绑定 `chitchat` 角色），确保回复口语化、无思维链拖延且极速首字输出。
- **不向前端推实时草稿字幕**：后台流式 Paraformer 仅用于辅助神经判停与打断确认，服务端不向前端推送 `transcript_partial`，仅在 SenseVoiceSmall 句尾精修并通过 `UtteranceFilter` 后下发权威 `transcript_final`。
