# 实时语音通信协议规范（SSOT）

> **权威基线**：`contracts/proto/agent/v2/voice_signaling.proto`、`crates/voice-media/src/{signaling.rs,main.rs,tts_client.rs,turn_detector.rs,llm_client/*}`、`crates/gateway-server/src/{server/router.rs,domains/chat/http/*,server/ext/*}`  
> **配套专题**：[全链路语音架构](./architecture.md) · [状态机与打断/判停规范](./state-machine.md) · [PSTN 代打电话三方房间规范](./pstn-design.md)

---

## 1. 对外 HTTP 接口（`gateway-server :18000`，经 Caddy `:443` 暴露）

所有 `/api/voice/*` 接口均要求 `Authorization: Bearer <user_jwt>`，遵循项目统一 `/api/<模块>/<动作>`（仅 `GET` / `POST`）规范。

| 方法与路径 | 用途 | 关键请求参数 | 响应结构 / 说明 |
| :--- | :--- | :--- | :--- |
| `GET /api/voice/config` | Web/Android 统一语音配置与可用音色目录 | 无 | `200`: `{ default_voice, asr_models, tts_models, system_voices, voices }`；`system_voices` 动态探测本地 GPU TTS 网关 `/health` 返回 3 个本地克隆音色（`my_voice` / `my_voice_calm` / `my_voice_bright`）并附带 3 个 Edge-TTS 音色（`zh-CN-XiaoxiaoNeural` / `zh-CN-YunxiNeural` / `zh-HK-HiuMaanNeural`） |
| `GET /api/voice/voices` | 查询当前用户私有克隆音色列表 | 无 | `200`: `VoiceProfile[]`（`id`, `name`, `model_id`, `upstream_voice_id`, `status`, `language: "zh-CN"`, `is_free: true`, `is_cloned: true`, `sample_rate: 24000`） |
| `POST /api/voice/sessions`<br/>`POST /api/voice/webrtc/session` | 创建 LiveKit 语音房间、签发 HS256 JWT 并调度 `voice-media` 进房 | `{ conversation_id / thread_id, voice_id / system_model_id, speed? }`（`speed ∈ [0.5, 2.0]`，默认 `1.0`；`asr_mode` 锁定 `"dual"`） | `200`: `{ session_id, livekit_url, token, room_name, voice_id, output_sample_rate: 24000 }`；错误码 `400 INVALID_SPEED`、`503 VOICE_NOT_CONFIGURED`、`503 VOICE_MEDIA_UNAVAILABLE` |
| `POST /api/voice/preview` | 音色试听（代理请求本地 GPU TTS 网关 `:19880/tts`） | `{ voice_id, text?, speed? }` | `200` 音频流；失败显式报错，严禁静默跨音色降级 |
| `POST /api/voice/transcribe` | 短语音转写（代理至 `voice-media :18201/v1/asr/transcribe` 复用常驻 SenseVoiceSmall） | `{ pcm_16k_base64 }`（16kHz mono s16le PCM/WAV base64，请求体上限 `2 MiB`） | `200`: `{ text, lang, emotion, duration_ms, asr_ms }`（供代打电话耳语「按住说话」实时转写） |
| `POST /api/voice/delete` | 删除用户私有克隆音色 | `{ voice_id }` | `200`: `{ deleted: true }`（联动异步清理存储资产） |
| `GET /api/voice/asr-model/info` | Android 端侧离线 ASR 模型元信息 | 无 | `200`: 模型版本、文件大小与下载路径 |
| `GET /api/voice/asr-model/download`<br/>`GET /api/voice/asr-model/streaming-zipformer/download` | Android 端侧离线模型下载 | 无 | `200` 二进制归档流 |
| `POST /api/voice/{barge-in,enroll,import-onnx,chat/stream}` | 已退役兼容端点 | — | 统一返回 `501 SPEECH_MODEL_UNAVAILABLE`（实时打断与通话全量收敛至 LiveKit WebRTC + 服务端 VAD；Edge-TTS 经 `voice-media` `ffmpeg` 并发双管道真流式解码；Web/Android 建连后 `8s` 未收到服务端 `session_ready` 即报错挂断，禁止假就绪） |

---

## 2. 内部服务接口（仅 `127.0.0.1` 回环通信）

### 2.1 `gateway-server` 内部语音对话接口（`:18000`）

鉴权要求：同时校验 `X-Internal-Secret: <APP_SECRET_KEY>` 与 `Authorization: Bearer <user_jwt>`。

#### `POST /api/chat/voice-prepare`
执行鉴权、语音路由图（`voice_fast`、`force_disable_thinking=true`、`chitchat` 角色绑定，禁 RAG/禁工具）、语音历史裁剪与 `user` 消息落库，返回直连上游 LLM 所需的 `PreparedChatTurn`；支持 `warmup: true` 无副作用预热模式（`TurnPersistMode::DryRunWarmup`，不落库消息）。

- **请求体**：
  ```json
  {
    "thread_id": "conv-uuid",
    "message": "今天北京天气怎么样？",
    "models": { "chat": "deepseek-chat" },
    "kb_ids": [],
    "warmup": false
  }
  ```
- **常规响应 (`200`)**：
  ```json
  {
    "url": "https://api.example.com/v1/chat/completions",
    "api_key": "<resolved_upstream_key>",
    "payload_json": "{\"model\":\"...\",\"messages\":[...],\"stream\":true}",
    "model_id": "deepseek-chat",
    "user_message_id": "msg-uuid",
    "user_id": "1001",
    "is_first_turn": true
  }
  ```
- **预热响应 (`warmup: true`, `200`)**：
  ```json
  {
    "url": "https://api.example.com/v1/chat/completions",
    "api_key": "<resolved_upstream_key>",
    "payload_json": "{\"model\":\"...\",\"messages\":[...],\"stream\":true}",
    "model_id": "deepseek-chat",
    "warmup": true
  }
  ```

#### `POST /api/chat/voice-commit`
持久化本轮语音对话的助手回复（以及首句问候快路径的 `user_text`）、扣减 Token 额度，并在首轮会话仍为默认标题时自动触发标题生成。**数据库写入失败时严格返回 `500 MESSAGE_ERROR`**。

- **请求体**：
  ```json
  {
    "thread_id": "conv-uuid",
    "user_text": "你好",
    "assistant_text": "你好呀！我在呢，有什么可以帮你的？",
    "model_id": "deepseek-chat",
    "total_tokens": 128
  }
  ```
- **响应**：`200` 成功；`400 MISSING_THREAD_ID` / `403` / `404 CONVERSATION_ACCESS_ERROR` / `500 MESSAGE_ERROR`。

---

### 2.2 `voice-media` 内部控制面接口（`127.0.0.1:18201`）

单请求上限：`2 MiB`（支持最长 ~30s 16kHz PCM base64 转写），I/O 超时：`15 s`。写操作校验 `X-Internal-Secret`（恒定时间比较）。

| 方法与路径 | 鉴权 | 说明 |
| :--- | :---: | :--- |
| `GET /health`、`GET /healthz` | 无 | 返回 `{ status: "ok", service: "voice-media", output_sample_rate: 24000, preroll_ms: 280, asr_ready, vad_engine, default_asr_mode, streaming_asr_ready, sensevoice_ready, active_sessions }` |
| `GET /readyz` | 无 | 执行启动自检（环形缓冲、重采样、淡出、VAD、打断机、信令编解码、PlaybackBuffer），成功 `200`，失败 `503` |
| `POST /v1/sessions/join` | `X-Internal-Secret` | 接收 `{ session_id, room_name, livekit_url, agent_token, user_jwt, conversation_id, voice_id, speed, asr_mode, call_mode?, target_audio_identity?, system_prompt_override?, opening_line?, call_id?, phone_number?, contact_name? }`，异步接入 LiveKit 房间 |
| `POST /v1/sessions/leave` | `X-Internal-Secret` | 接收 `{ room_name }`，取消会话任务并离开房间，返回 `{ status: "ok", removed: bool }` |
| `POST /v1/asr/transcribe` | `X-Internal-Secret` | 接收 `{ pcm_16k_base64 \| audio_base64 }`（16kHz s16le PCM 或 44B 头 WAV），经 `spawn_blocking` 调用常驻 SenseVoiceSmall 返回 `{ text, lang, emotion, duration_ms, asr_ms }` |
| `POST /v1/signaling/validate` | 无 | 校验并规范化回显 `VoiceSignalingEvent` Proto3 oneof JSON |

---

### 2.3 `agent-turn-detector.service` 双信号判停接口（`127.0.0.1:18202`）

#### `POST /v1/turn-predict`
由 `voice-media` 以 **`160 ms`** 严格超时调用（超时或失败回退启发式判停）。

- **请求体**：
  ```json
  {
    "transcript": "帮我查一下明天的",
    "history": [{ "role": "assistant", "content": "请问您想查哪天的日程？" }],
    "pcm16_b64": "<base64 encoded little-endian i16 PCM, max 8s @ 16kHz>",
    "sample_rate": 16000,
    "silence_ms": 200
  }
  ```
- **响应体 (`200`)**：
  ```json
  {
    "probability": 0.24,
    "complete": false,
    "audio_prob": 0.31,
    "text_prob": 0.18,
    "latency_ms": 42.5,
    "mode": "dual"
  }
  ```

---

### 2.4 `cosyvoice-tts.service` 语音合成接口（`127.0.0.1:19880`）

支持 `Authorization: Bearer <APP_SECRET_KEY>`，默认 `COSYVOICE_TOKEN_HOP_LEN=25`。

| 协议与路径 | 用途 | 交互契约 |
| :--- | :--- | :--- |
| `GET /health` | 健康与可用音色探测 | 返回 `{ status, active_engine, speakers: ["my_voice", "my_voice_calm", "my_voice_bright"] }` |
| `POST /tts` | HTTP 流式合成、音色试听、启动问候预合成与进房 GPU 预热 | JSON 请求 `{ text, voice, speed, format: "pcm" \| "mp3" }`；本地 GPU TTS 引擎返回原生 24kHz mono s16le PCM 流，Edge-TTS 返回 MP3 流 |
| `WS /ws/tts` | 本地 GPU TTS 网关 **双向流式合成**（实时通话主链路） | 1. 客户端首帧发送 JSON 初始化：`{"voice":"my_voice","speed":1.0}`<br/>2. 逐个 LLM delta 发送 JSON：`{"text":"今天天气不错"}`（保留英文空格，仅剥离 `*`/`#`/`~`/`>`/`|`/`\``）<br/>3. LLM 结束后发送 `{"eof":true}`，**禁止立即发送 WS Close 帧**（避免 RFC 6455 对端断流丢弃尾包）<br/>4. 服务端持续推送二进制 `24000 Hz / 1 ch / s16le PCM` 帧，合成完毕后由服务端主动关闭连接（单帧读超时 `25 s`） |

---

## 3. LiveKit DataChannel 信令协议（Proto3 oneof JSON）

严格对齐 `contracts/proto/agent/v2/voice_signaling.proto` 与 `crates/voice-media/src/signaling.rs`（`serde_json` 标准序列化），通过 LiveKit **可靠（`reliable: true`）** DataChannel 传输。

### 3.1 下行事件（Server → Client，共 13 种）

外层信封结构：

```json
{
  "seq": 12,
  "timestamp_ms": 1700000000100,
  "<oneof_payload_name>": { ... }
}
```

`seq` 由 `SignalingBus` 内 `AtomicU64` 单调递增分配，客户端丢弃 `seq < lastSeq` 的乱序旧包。

| # | Oneof 字段名 | Payload 字段 | 触发时机与语义 |
| :-: | :--- | :--- | :--- |
| 1 | `session_ready` | `{ "session_id": string, "output_sample_rate": 24000 }` | `voice-media` 加入房间就绪或收到 `session_start` 后回复，客户端进入聆听态 |
| 2 | `turn_start` | `{ "turn_id": string }` | 新助手轮次开始（如 `"t-1"`），解锁客户端 `VoiceTurnGate` 并切换至 `thinking` |
| 3 | `vad_state` | `{ "speaking": bool, "amplitude": f32, "turn_complete_prob": f32 }` | **唯一 `userSpeaking` 权威源**：状态跳变立即推送，稳态 ~10Hz 推送 `amplitude ∈ [0,1]`；`NaN/Inf` 自动归零 |
| 4 | `transcript_partial` | `{ "turn_id": string, "text": string }` | 协议保留字段（当前基线中后台 Paraformer **不向前端推送**草稿字幕，避免闪烁） |
| 5 | `transcript_final` | `{ "turn_id": string, "text": string }` | SenseVoiceSmall 句尾精修并通过 `UtteranceFilter` 后的最终用户转写 |
| 6 | `soft_pause` | `{ "turn_id": string, "fade_out_ms": 30 }` | 播报期检测到疑似人声，客户端进入 `checking_barge_in` 并执行 30ms 本地淡出 |
| 7 | `hard_cancel` | `{ "turn_id": string, "reason": string }` | 确认真实打断（如 `"user_barge_in"` / `"client_interrupt"`），触发 `VoiceTurnGate.hardCancel()` 并清空播报 |
| 8 | `resume_playback` | `{ "turn_id": string }` | `<150ms` 短噪声/咳嗽结束，恢复播放并退出 `checking_barge_in` |
| 9 | `assistant_token` | `{ "turn_id": string, "text": string }` | 助手流式字幕增量（或首句问候快路径整句文本） |
| 10 | `turn_done` | `{ "turn_id": string, "ttfa_ms": u32, "e2e_ms": u32 }` | 本轮播报结束，释放 `VoiceTurnGate` 并上报 TTFA / E2E 延迟指标 |
| 11 | `error` | `{ "code": string, "message": string }` | 显式错误上报（如 `VOICE_TURN_ERROR`、`TTS_STREAM_ERROR`），绝不静默降级 |
| 12 | `call_state` | `{ "call_id": string, "state": string, "phone_number": string, "contact_name": string, "driver": string, "reason": string, "duration_ms": u64 }` | PSTN 通话状态广播（`dialing` / `ringing` / `active` / `human_takeover` / `ended` / `failed`） |
| 13 | `dtmf_sent` | `{ "call_id": string, "digit": string }` | PSTN 分机号/IVR 按键已下发回执 |

### 3.2 上行控制指令（Client → Server，共 9 种）

采用 `serde(tag = "type", rename_all = "snake_case")` 扁平 JSON 格式：

| # | `type` | 完整字段定义 | 服务端行为 |
| :-: | :--- | :--- | :--- |
| 1 | `session_start` | `{ "type": "session_start", "thread_id"?, "system_model_id"?, "voice_id"?, "speed"?, "asr_mode"?, "models"?, "kb_ids"? }` | 更新 `MutableSessionState`（含 `kb_ids` 字段透传以保持协议对称，语音热路径仍禁 RAG）并回复 `session_ready` |
| 2 | `text_turn` | `{ "type": "text_turn", "text": string }` | 客户端文本直接触发一轮助手回复（置位 `client_asr_active` 并 3s 内文本去重） |
| 3 | `interrupt` | `{ "type": "interrupt" }` | 立即取消在途轮次、清空 `PlaybackBuffer` 并下发 `hard_cancel` |
| 4 | `speech_end` | `{ "type": "speech_end" }` | 唤醒 `speech_end_notify`，通知 `TurnAsrPipeline` 立即 `flush()` 提交当前语句 |
| 5 | `call_active` | `{ "type": "call_active", "opening_line"?: string }` | `pstn-bridge` 捕获对端接通后触发 AI 首句开场白 |
| 6 | `human_takeover` | `{ "type": "human_takeover", "active": bool, "release_sco"?: bool }` | 切换人工接管（暂停/恢复 AI 回复并保持实时 ASR 字幕；客户端默认传 `release_sco: false` 保持后端电话通道不断连、由 App 麦克风直连房间对讲） |
| 7 | `send_dtmf` | `{ "type": "send_dtmf", "digits": string }` | 请求 `pstn-bridge` 发送 DTMF 按键（`0-9`, `*`, `#`） |
| 8 | `whisper_hint` | `{ "type": "whisper_hint", "text": string, "speak_now": bool }` | PSTN 通话中主人在端侧发送实时提词/指令（`speak_now=true` 时立即触发转述，`false` 时注入下一轮上下文） |
| 9 | `hangup_call` | `{ "type": "hangup_call", "reason"?: string }` | 请求 `pstn-bridge` 挂断电话，同时触发 `voice-media` 立即置终态、`HardCancel` 停播并退出房间 |

### 3.3 线格式示例

```json
// 下行：新轮次开始
{"seq":7,"timestamp_ms":1700000000100,"turn_start":{"turn_id":"t-7"}}

// 下行：两阶段柔和打断
{"seq":14,"timestamp_ms":1700000000500,"soft_pause":{"turn_id":"t-7","fade_out_ms":30}}

// 上行：会话初始化/更新
{"type":"session_start","thread_id":"th-1","voice_id":"local:cosyvoice2:my_voice","speed":1.0,"asr_mode":"dual","models":{"chat":"deepseek-chat"},"kb_ids":[]}
```
