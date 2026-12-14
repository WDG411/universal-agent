# `voice-media` — 纯 Rust LiveKit WebRTC 实时语音媒体引擎

`voice-media` 是 `agent-react` 的低延迟全双工语音媒体网关：直接以官方 Rust `livekit` SDK (`libwebrtc`) 接入本地 LiveKit SFU，在进程内完成 **16kHz 上行音频采集 → Silero VAD v5 + Zipformer / SenseVoiceSmall 识别 → 两阶段 Barge-in 打断 → Gateway LLM SSE 流式分句 → CosyVoice2 / Edge-TTS 流式合成 → 24kHz WebRTC 20ms Pacer 播报** 的端到端闭环。

## 架构与模块划分

```text
LiveKit SFU (16kHz uplink PCM + DataChannel)
   │
   ├── rtc_engine.rs      房间生命周期、音轨发布/订阅、串行 Turn 调度与上行主循环
   ├── rtc_control.rs     客户端 DataChannel 控制帧解析 (session_start / text_turn / interrupt / speech_end)
   ├── asr_pipeline.rs    三模式策略流水线 (Dual / Zipformer / SenseVoice) + 280ms 预滚缓冲
   │     ├── vad_silero.rs     Silero VAD v5 (ONNX Runtime / Sherpa C-API)，零每帧分配滑动窗口
   │     ├── asr_zipformer.rs  StreamingAsrEngine / StreamingAsrSession (Zipformer 流式转写)
   │     ├── asr_sensevoice.rs OfflineAsrEngine (SenseVoiceSmall 离线精修 + 标点/语种/情绪)
   │     └── sherpa_ffi.rs     libloading 动态加载 sherpa-onnx C-API
   ├── turn.rs            两阶段打断状态机 (30ms SoftPause 淡出 → HardCancel / ResumePlayback)
   ├── llm_client.rs      Gateway `/api/chat/stream` SSE 解析器 + 低首字延迟分句器 (ClauseSplitter)
   ├── tts_client.rs      CosyVoice2 (原生 24kHz PCM 流式) / Edge-TTS (MP3→ffmpeg) 客户端 + 复用字节解码器
   ├── playback.rs        线程安全 24kHz PCM 播放队列 (VecDeque 整块拷贝) + 20ms WebRTC Pacer
   ├── audio.rs           无堆分配 RMS、280ms 环形缓冲、16k↔24k 重采样、30ms 淡入淡出包络
   ├── signaling.rs       零依赖 RFC 8259 JSON 信令编解码与协议校验
   └── main.rs            CLI (`--check` / `--serve`) 与内部 HTTP 控制面 (`/healthz`, `/readyz`, `/v1/sessions/*`)
```

## 三模式 ASR 接口架构

通过 `AsrPipelineFactory` 与 `StreamingAsrEngine` / `OfflineAsrEngine` / `AcousticVad` Trait 解耦，支持运行期默认配置及单会话 `session_start.asr_mode` 动态指定：

| 模式 (`VOICE_ASR_MODE` / `asr_mode`) | 别名 | 流水线行为 | 适用场景 |
| --- | --- | --- | --- |
| `dual`（默认） | — | Silero VAD v5 + Zipformer 实时输出 `transcript_partial` + 句末 SenseVoiceSmall 精修（含自动标点、ITN、语种、情绪；若离线失败自动回退 Zipformer） | 兼顾实时字幕与高准确率 |
| `zipformer` | `streaming`, `server_streaming` | Silero VAD v5 + 纯 Zipformer 流式识别（自动跳过预滚/整句 PCM 拷贝） | 极低延迟纯流式 |
| `sensevoice` | `sensevoice_small`, `offline`, `server_offline` | Silero VAD v5 + 纯 SenseVoiceSmall 句末识别 | 追求离线精度与多语种/情绪标签 |

> 若所请求的引擎未加载，`AsrPipelineFactory::resolve_mode` 会自动降级到已就绪的可用引擎；若 Silero VAD 模型不可用，自动回退至 `EnergyAcousticVad`。

## 客户端 DataChannel 控制协议

客户端可通过 LiveKit DataChannel 发送 JSON 控制帧：

- `{"type":"session_start","thread_id":"...","system_model_id":"...","voice_id":"...","speed":1.0,"asr_mode":"dual","models":{...}}`：更新会话参数并回复 `session_ready`。
- `{"type":"text_turn","text":"..."}`：以客户端文本直接触发一轮对话（自动置位 `client_asr_active` 并去重）。
- `{"type":"interrupt"}`：立即清空播放队列、取消在途 Turn 并下发 `hard_cancel`。
- `{"type":"speech_end"}`：通知上行 `TurnAsrPipeline` 立即执行 `flush()`，在静音尾判之前提前提交当前句末识别结果。

## 环境变量

| 变量名 | 默认值 | 说明 |
| --- | --- | --- |
| `VOICE_MEDIA_BIND` | `127.0.0.1:19890` | HTTP 控制面监听地址（也可通过 `--bind` 覆盖） |
| `GATEWAY_BASE_URL` | `http://127.0.0.1:18000` | `gateway-server` 地址（调用 `/api/chat/stream`） |
| `COSYVOICE_ENDPOINT` | `http://127.0.0.1:19880` | 本地 TTS 网关地址（调用 `/tts`） |
| `APP_SECRET_KEY` | 空（开发免鉴权） | 内部接口 `X-Internal-Secret` 与 TTS `Bearer` 鉴权密钥 |
| `VOICE_ASR_MODE` | `dual` | 默认 ASR 模式：`dual` / `zipformer` / `sensevoice` |
| `SHERPA_ONNX_LIB_DIR` | `$HOME/local-asr/sherpa-c-api/lib` | `libsherpa-onnx-c-api.so` 所在目录 |
| `SILERO_VAD_MODEL_PATH` | `$HOME/local-asr/models/silero-vad/silero_vad.onnx` | Silero VAD v5 ONNX 模型路径 |
| `VOICE_STREAMING_ASR_MODEL_DIR` | `$HOME/local-asr/models/streaming-zipformer-zh-en` | Streaming Zipformer 模型目录 |
| `SENSEVOICE_MODEL_DIR` | `$HOME/local-asr/models/sense-voice` | SenseVoiceSmall 模型目录 |
| `LK_CUSTOM_WEBRTC` | — | 编译期指向预编译 `libwebrtc` 目录（构建必需） |

## 构建与测试

```bash
cd "$HOME/agent-react-deploy/source"
export PATH="$HOME/.cargo/bin:$PATH"
export CC=clang-22 CXX=clang++-22
export LK_CUSTOM_WEBRTC="$HOME/.cache/livekit-webrtc/webrtc-a6e4448/linux-x64-release"

# 运行全部单元测试（应为 0 error, 0 warning）
cargo test -p voice-media

# 启动自检
cargo run -p voice-media -- --check

# 启动服务
cargo run -p voice-media -- --serve --bind 127.0.0.1:19890
```
