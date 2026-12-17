# `voice-media` — 纯 Rust LiveKit WebRTC 实时语音媒体引擎

`voice-media` 是 `agent-react` 的低延迟全双工语音媒体网关（默认生产端口 `:18201`，`MemoryMax=3G`）：以官方 Rust `livekit` SDK (`libwebrtc`) 接入本地 LiveKit SFU（`:7880`），在进程内完成 **16kHz 上行采集 → Silero VAD v5 + 后台流式 Paraformer + 双信号神经判停 (`:18202`) + SenseVoiceSmall 句尾精修 + `UtteranceFilter` 滤噪 → 两阶段自然打断 → `voice-prepare` + 持久 HTTP/2 直连上游 LLM SSE → 本地 GPU TTS 网关 `/ws/tts` 双向流式合成 (`:19880`) → 24kHz WebRTC 20ms Pacer 播报 → `voice-commit` 落库** 的端到端闭环，并原生支撑 PSTN 代打电话三方房间门控与流式控制标签过滤。

详细架构、状态机与协议规范见：
- [全链路语音架构](../../docs/voice/architecture.md)
- [9 态状态机、打断与双信号判停](../../docs/voice/state-machine.md)
- [语音通信协议规范](../../docs/voice/protocol.md)
- [PSTN 代打电话三方房间规范](../../docs/voice/pstn-design.md)

---

## 架构与模块划分

原 `session.rs`、`livekit_bridge.rs` 与单体 `rtc_engine.rs` 已彻底移除，当前核心代码组织如下：

```text
crates/voice-media/src/
├── main.rs                 # CLI (--check / --serve) 与内部控制面 HTTP (/health, /healthz, /readyz, /v1/sessions/*, /v1/signaling/validate)
├── lib.rs                  # Crate 顶层模块导出
├── rtc/
│   ├── mod.rs              # SignalingBus（Arc<Room> + AtomicU64 单调序号 DataChannel 发布总线）
│   ├── registry.rs         # VoiceEngine、VoiceEngineConfig、RAII 会话注册表、进房/首句并发预热
│   ├── room_session.rs     # LiveKit 房间生命周期、600s 空闲超时、24kHz 音轨发布与上行订阅
│   ├── uplink.rs           # 16kHz 上行主循环（Silero VAD v5 + Paraformer + 双信号判停 + 两阶段打断 + PSTN 门控）
│   ├── turn_executor.rs    # 严格串行 Turn 执行器（旧轮次取消并 await 退出 -> 问候快路径 / LLM 调度）
│   └── turn_tts.rs         # 本地 GPU TTS 双向流与 Edge-TTS 播报执行子模块
├── rtc_control.rs          # 客户端 9 种 DataChannel 控制指令分发与 MutableSessionState
├── signaling.rs            # serde_json 标准 Proto3 oneof JSON（13 下行事件 + 9 上行指令）
├── control_tags.rs         # PSTN 流式 LLM 控制标签拦截器（[DTMF:X] / [END_CALL] / [END_CALL:<reason>]）
├── pstn_policy.rs          # 驱动无关 PSTN 单调生命周期门控（Unanswered->Active->Ended）与运营商失败播报识别
├── asr_pipeline/
│   ├── mod.rs              # TurnAsrPipeline（Dual/Zipformer/SenseVoice）+ 280ms 预滚 + UtteranceFilter 滤噪
│   └── tests.rs            # ASR 管线与滤噪单元测试
├── vad.rs                  # VAD 公共状态与帧级抽象
├── vad_silero.rs           # Silero VAD v5 (min_silence_duration=0.10, ONSET=60ms, MIN_SPEECH=120ms, SHORT_NOISE=250ms)
├── asr_streaming.rs        # 后台流式 Paraformer / Zipformer（仅辅助判停与打断确认，不推 transcript_partial）
├── asr_sensevoice.rs       # SenseVoiceSmall 离线句尾精修（自动标点、ITN、语种、情绪、声学事件）
├── sherpa_ffi.rs           # libloading 动态加载 libsherpa-onnx-c-api.so
├── turn.rs                 # BargeInController（30ms SoftPause 淡出 -> 150ms HardCancel / 咳嗽 ResumePlayback）
├── turn_detector.rs        # DualTurnDetectorClient（:18202/v1/turn-predict，160ms 超时回退启发式 0.72）
├── greeting.rs             # GreetingCache（启动后台预合成 my_voice / my_voice_calm / my_voice_bright 24kHz PCM，RAM <10ms TTFA）
├── llm_client/
│   ├── mod.rs              # /api/chat/voice-prepare（含 warmup:true）-> 持久 HTTP/2 直连上游 LLM SSE -> /api/chat/voice-commit
│   ├── sse_parsers.rs      # OpenAI / Anthropic / Gemini 上游流式增量解析器
│   └── tests.rs            # LLM 客户端单元测试
├── tts_client.rs           # 本地 GPU 多引擎 TTS 网关 (/ws/tts 双向流 + /tts 预热/试听) / Edge-TTS (MP3->ffmpeg) + PcmByteDecoder
├── playback.rs             # 线程安全 24kHz PCM 播放队列 + 20ms (480 样本 / 960B) WebRTC Pacer
└── audio.rs                # 零堆分配 RMS、280ms 环形缓冲、16k<->24k 重采样、30ms 淡入淡出包络
```

---

## 核心运行时特性

- **后台流式 Paraformer + SenseVoiceSmall 双路精修**：默认锁定 `dual` 模式。后台流式 Paraformer 仅用于双信号神经判停的实时文本输入与播报期提前硬打断确认，**不向前端推送 `transcript_partial` 草稿字幕**；用户最终字幕以 SenseVoiceSmall 精修并通过 `UtteranceFilter` 滤噪后的 `transcript_final` 为准。
- **双信号神经判停**：静音满 200ms 时并发查询本地 `agent-turn-detector.service`（`127.0.0.1:18202`，Smart Turn v3.2 + LiveKit turn-detector v0.4.1-intl），160ms 硬超时自动回退本地启发式判停（阈值 `0.72`）；判定未说完时静音上限由 `520ms` 动态延长至 `1300ms`。
- **低延迟三机制**：
  1. 启动后台预合成默认克隆音色（`my_voice`、`my_voice_calm`、`my_voice_bright`）问候语至 RAM，首轮纯问候 `<10ms` TTFA；
  2. 进房与首句问候后并发执行 `warmup: true` 无副作用预热（上游 LLM HTTP/2 连接池 + 本地 GPU TTS 网关）；
  3. 常规轮次经 `/api/chat/voice-prepare` 获取直连参数，持久 HTTP/2 直连上游 LLM SSE，delta 直接喂入 TTS 网关 `/ws/tts` 双向流（`COSYVOICE_TOKEN_HOP_LEN=25`）。
- **DataChannel 协议（13 下行 + 9 上行）**：
  - 下行：`session_ready`、`turn_start`、`vad_state`（唯一 `userSpeaking` 真相源）、`transcript_partial`（协议保留不推送）、`transcript_final`、`soft_pause`、`hard_cancel`、`resume_playback`、`assistant_token`、`turn_done`、`error`、`call_state`、`dtmf_sent`。
  - 上行：`session_start`（含 `kb_ids`）、`text_turn`、`interrupt`、`speech_end`、`call_active`、`human_takeover`、`send_dtmf`、`whisper_hint`、`hangup_call`。

---

## 环境变量

| 变量名 | 默认值 | 说明 |
| :--- | :--- | :--- |
| `VOICE_MEDIA_BIND` | `127.0.0.1:19890`（生产通过 `--bind 127.0.0.1:18201` 指定） | HTTP 控制面监听地址 |
| `GATEWAY_BASE_URL` | `http://127.0.0.1:18000` | `gateway-server` 地址（调用 `/api/chat/voice-{prepare,commit}`） |
| `COSYVOICE_ENDPOINT` | `http://127.0.0.1:19880` | 本地 GPU 多引擎 TTS 网关地址（`/ws/tts` 双向流与 `/tts` 预热） |
| `TURN_DETECTOR_URL` | 空（生产配 `http://127.0.0.1:18202`） | 双信号神经判停服务地址（未配置时自动使用启发式回退） |
| `APP_SECRET_KEY` | 必填（`--serve` 模式不能为空） | 内部接口 `X-Internal-Secret` 与 TTS `Bearer` 鉴权密钥 |
| `VOICE_ASR_MODE` | `dual` | 默认 ASR 模式：`dual` / `zipformer` / `sensevoice` |
| `SHERPA_ONNX_LIB_DIR` | `$HOME/local-asr/sherpa-c-api/lib` | `libsherpa-onnx-c-api.so` 所在目录 |
| `SILERO_VAD_MODEL_PATH` | `$HOME/local-asr/models/silero-vad/silero_vad.onnx` | Silero VAD v5 ONNX 模型路径 |
| `VOICE_STREAMING_ASR_MODEL_DIR` | `$HOME/local-asr/models/streaming-paraformer-bilingual-zh-en` | 后台流式 Paraformer（或 Zipformer）模型目录 |
| `SENSEVOICE_MODEL_DIR` | `$HOME/local-asr/models/sense-voice` | SenseVoiceSmall 句尾精修模型目录 |
| `LK_CUSTOM_WEBRTC` | — | 编译期指向预编译 `libwebrtc` 目录（构建必需） |

---

## 构建与测试

```bash
export PATH="$HOME/.cargo/bin:$PATH"
export LK_CUSTOM_WEBRTC="$HOME/.cache/livekit-webrtc/webrtc-a6e4448/linux-x64-release"

# 运行全部单元测试（应为 0 error, 0 warning）
cargo test -p voice-media

# 启动自检
cargo run -p voice-media -- --check

# 启动生产端口服务
APP_SECRET_KEY="<your-secret>" TURN_DETECTOR_URL="http://127.0.0.1:18202" COSYVOICE_ENDPOINT="http://127.0.0.1:19880" cargo run -p voice-media -- --serve --bind 127.0.0.1:18201
```
