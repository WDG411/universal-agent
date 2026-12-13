# 模块设计文档 06：实时语音与克隆音色模块（Realtime Voice & Cloned Voices）

- **文档版本**：2026-12-13
- **适用范围**：`crates/voice-media`（待独立建 Crate）、`crates/ai-runtime/src/{voice_bridge,prod_adapters}.rs`、`crates/gateway-server`、`frontend/src/features/voice`、Android 实时语音客户端
- **核对基线**：历史提交 `f5a4fd9`、数据库迁移 `deploy/migrations/001_schema.sql`、信令契约 `contracts/proto/agent/v2/voice_signaling.proto`、当前 Rust/React 实现

---

## 1. 模块定位与边界

### 1.1 核心职责

实时语音与克隆音色模块负责低延迟全双工 WebRTC 实时语音通话与用户私有克隆音色全生命周期管理：

1. **实时语音接入与会话控制面（`gateway-server`）**：管理用户私有克隆音色（`identity.voice_profiles`）及 MinIO 参考音频/预编码声纹资产；签发标准 LiveKit HS256 JWT 房间接入令牌（`POST /api/voice/sessions`）；向 Web 与 Android 提供真实可用的音色目录（严禁硬编码假音色）。
2. **独立实时媒体网关（`crates/voice-media`，独立二进制部署）**：作为 LiveKit Agent 参与者接入房间，承担 280ms 预滚（Pre-roll）环形缓冲、ONNX Silero VAD（含自适应底噪 RMS+ZCR 回退）、`<20ms` 语义端点检测（Turn Detection）、双阶段自然打断（`soft_pause` 30ms 本地淡出 → `resume_playback` 或 `hard_cancel`）、10 种 LiveKit DataChannel 信令收发与原生 24kHz mono s16le PCM 下行推流。与控制面解耦部署，业务发版不中断在线通话。
3. **纯对话实时推理桥接（`crates/ai-runtime/src/voice_bridge.rs`）**：串联单通道流式 ASR（80–160ms 帧节奏，禁止 Two-Pass 停顿）、纯对话流式 LLM（`VoiceLlmScheduler`，支持毫秒级 `Arc<AtomicBool>` 硬取消）、4–6 字首包微切分（`split_streaming_deltas`）以及本地自托管 CosyVoice2-0.5B（`cosyvoice-tts.service :19880`）双向流式 24kHz PCM 合成与两级声纹缓存（`SpeakerPromptCache`）。

### 1.2 明确不做什么（不可逾越的红线）

- **语音模式严禁 RAG 与工具调用**：`VOICE_RAG_ENABLED = false` 通过编译期 `const _: () = assert!(!VOICE_RAG_ENABLED);` 与运行时 `assert!` 双重锁定，`VoiceLlmScheduler` 强制传入空工具列表（`EmptyVoiceToolset`），若上游模型意外吐出 `LlmEvent::ToolCall` 必须立即拒绝并返回 `Err(VoiceLlmError::ToolsForbiddenInVoice)`；长期记忆（`memory` Schema）与合规异步写库默认不进入语音热路径。
- **零假音色（Zero Fake Voices）**：严禁在网关或前端硬编码不存在于真实存储/推理后端的占位音色；音色列表必须来自数据库 `identity.voice_profiles`（`status = 'ready'`）及已核验真实就绪的 CosyVoice2-0.5B 可用音色集合。
- **严禁静默跨音色 / 跨引擎回退**：当用户选定的克隆音色缺失、未就绪或 CosyVoice2-0.5B（`:19880`）不可用/返回非 200/返回空流时，必须显式返回 `TtsError::VoiceNotFound` 或 `TtsError::Unavailable` 并通过 DataChannel 推送 `error` 信令告知用户，**绝对禁止静默切换为其他音色或 Edge-TTS 等其他引擎**。
- **严禁 MP3 转码与 Two-Pass ASR 停顿**：TTS 输出严格遵循原生 `24000 Hz / 1 ch / s16le PCM` 契约（`AudioChunk::validate_contract` 显式拦截 `ID3` 帧头与奇数字节流）；ASR 禁止启用 Two-Pass 重打分（`two_pass_enabled` 必须为 `false`）。

### 1.3 对外提供的 Rust Trait / Service 接口与跨模块依赖

#### 已在 `crates/ai-runtime/src/{voice_bridge,prod_adapters}.rs` 定义的核心接口

| 类型 / Trait | 所在文件 | 职责说明 |
| :--- | :--- | :--- |
| `CancellationToken` | `voice_bridge.rs` | 基于 `Arc<AtomicBool>` 的毫秒级共享硬取消句柄，贯穿 LLM 与 TTS 流 |
| `VoiceLlmScheduler` / `EmptyVoiceToolset` | `voice_bridge.rs` | 纯对话语音 LLM 调度器，编译期+运行时双重断言无 RAG、无 Tool |
| `StreamingAsr` / `StreamingAsrConfig` | `voice_bridge.rs` | 单通道流式 ASR 抽象（校验 `cadence_ms ∈ [80, 160]` 且 `two_pass_enabled == false`） |
| `CosyVoice2Client` / `CosyVoice2Bridge` / `CosyVoice2HttpClient` | `voice_bridge.rs` / `prod_adapters.rs` | CosyVoice2-0.5B (`:19880`) 24kHz PCM 流式合成客户端与逐帧契约校验器（零回退） |
| `MinioPromptStore` / `VoiceprintEncoder` / `SpeakerPromptCache` | `voice_bridge.rs` / `prod_adapters.rs` | 内存热缓存（`RwLock<HashMap>`）+ MinIO 持久化两级声纹特征缓存 |
| `split_streaming_deltas` | `voice_bridge.rs` | 首包 4–6 字（优先标点切分）、后续按句末标点或 24 字切分的微切分器 |

#### 待建 `crates/voice-media` 对外接口与跨模块依赖

- `VoiceMediaEngine` / `LiveKitRoomSession`：管理房间生命周期、上行 16kHz 音频采集、280ms 预滚缓冲、Silero VAD + 语义端点检测、双阶段打断状态机与 20ms（960B）24kHz PCM 下行帧泵送。
- `VoiceProfileService`（`gateway-server`）：管理 `identity.voice_profiles` 音色注册（上传参考音频 → MinIO → 调用 CosyVoice2 预编码声纹 → 落库 `ready`）、试听、删除（触发 Outbox `q.resource.cleanup` 清理 MinIO 资产）。
- **跨模块依赖**：
  - `identity`：鉴权、会话撤销监听（会话被吊销时立即断开 LiveKit 房间）与 `identity.voice_profiles` 持久化。
  - `model_catalog`：读取用户选定的语音对话 `chat` 模型与 `asr`/`tts` 模型配置及额度校验。
  - `conversation`：语音轮次完成后将用户转写与助手最终回复（含 `cancelled: true` 被打断标记）异步落盘 `conversation.messages`，保持与文字会话历史一致。
  - `infra`（Outbox + MinIO）：克隆音色删除时经 `q.resource.cleanup` 清理 MinIO 参考音频与 `.prompt.bin` 声纹文件。

---

## 2. 历史实现继承与现状缺口对照

逐项对照历史提交 `f5a4fd9`（Python/FastAPI）、`deploy/migrations/001_schema.sql`、`contracts/proto/agent/v2/voice_signaling.proto` 与当前 Rust/React 实现：

| 能力域 | 历史实现 (`f5a4fd9`) | 当前现状 (Rust / React) | 缺口等级与待补齐细节 |
| :--- | :--- | :--- | :--- |
| **独立媒体网关 `crates/voice-media`** | 历史耦合在 Python `backend/app/modules/voice/webrtc_*.py` 内运行 | **`crates/voice-media/src/` 目录尚未创建**（仅在 `docs/architecture.md` 规划） | **P0 缺口**：新建 `crates/voice-media` 二进制 Crate，实现 LiveKit Agent 房间接入、音频帧处理与 DataChannel 编解码 |
| **LiveKit 房间令牌签发** | `webrtc_transport.py` 实现 `build_livekit_token`（HS256 JWT，含 `iss`, `sub`, `nbf`, `exp`, `jti`, `video: {roomJoin, room, canPublish, canSubscribe, canPublishData}`），`webrtc_session.py` 限制单用户最多 3 房间、600s 空闲超时、会话撤销强断 | `gateway-server/src/http.rs` 的 `handle_create_voice_session` **返回假令牌**（直接把 `session_id` 字符串当作 `token`），无 LiveKit API Key/Secret 签名、无房间配额与会话撤销联动 | **P0 缺口**：在 `GatewayConfig` 增加 `LIVEKIT_URL`/`LIVEKIT_API_KEY`/`LIVEKIT_API_SECRET`，实现标准 HS256 LiveKit AccessToken 签发与房间并发上限控制 |
| **音色目录与零假音色红线** | `service.py` + `repository.py` 从 PG `identity.voice_profiles` 查询用户私有音色，并合并真实就绪音色（历史曾含 Edge-TTS 回退链 `TtsFallbackChain`，新架构已废除） | `http.rs` 的 `handle_list_voices` 与 `handle_android_voice_config` **硬编码返回 `my_voice` / `my_voice_calm` 两个假音色**，未查库也未核验 CosyVoice2 真实可用性 | **P0 缺口（红线违规）**：立即移除硬编码假音色；改为查询 PG `identity.voice_profiles`（`status='ready'`）+ 真实核验过的默认克隆音色资产，缺失时返回空列表并明确提示 |
| **10 种语音信令事件** | 历史 `/api/voice/ws` 与 DataChannel 使用自定义 JSON 指令 | `contracts/proto/agent/v2/voice_signaling.proto` 与 `frontend/src/protocol/voice.ts` + `voiceCallReducer.ts` 已完整冻结 10 种事件（`session_ready`, `vad_state`, `transcript_partial`, `transcript_final`, `soft_pause`, `hard_cancel`, `resume_playback`, `assistant_token`, `turn_done`, `error`）及序号单调去重 | **P1 缺口**：Rust 侧尚未实现 10 种信令的序列化/发送器与 DataChannel `RoomCommandQueue`（容量 64） |
| **280ms Pre-roll VAD + 语义端点检测** | `webrtc_vad.py` 实现 `ServerVadSegmenter`：280ms 预滚队列 + Silero ONNX 512 采样点（32ms）滑窗（阈值 0.5，起音 160ms + 播报期确认 120ms = 280ms，静音 420ms 断句）+ 自适应底噪 RMS/ZCR 回退；`barge_in.py` 实现附和词/停播词规则门控 + 轻量语义判定 | 当前 Rust **尚未实现** 280ms 环形缓冲、ONNX Silero VAD、RMS/ZCR 回退与 `<20ms` 语义 Turn Detection（`turn_complete_prob`） | **P0 缺口**：在 `crates/voice-media` 实现零堆分配 280ms Pre-roll 环形缓冲、Silero VAD 与语义端点检测 |
| **双阶段柔和打断 (`soft_pause` → `resume_playback` / `hard_cancel`)** | 历史为后端 `evaluate_barge_in` 两层判定，前端 `VoiceCallOverlay.tsx` 已实现 `soft_pause` 30ms 本地音量淡出（`rampAudioVolume` 至 0.05）、`resume_playback` 20ms 恢复与 `hard_cancel` 15ms 停止并归档 `cancelled: true` | 前端状态机（`voiceCallReducer.ts`）与 UI 已就绪；后端 `voice-media` **尚未实现** `SoftPause`（30ms 淡出）→ 150ms 确认窗口 → `HardCancel`（触发 `CancellationToken::cancel()`）或误触发 `ResumePlayback` 状态机 | **P0 缺口**：在 `crates/voice-media` 实现双阶段打断状态机并与 `ai-runtime::CancellationToken` 联动 |
| **单通道流式 ASR** | `sherpa_streaming_asr.py` 实现本地 CPU `StreamingZipformerSession`（16kHz PCM16 帧，单帧 `<5ms`，尾静音 0.3s，无 GPU 显存占用） | `voice_bridge.rs` 已定义 `StreamingAsr` trait 及 80–160ms 节奏/禁 Two-Pass 校验，但**缺少生产级流式 ASR 适配器实现**（Sherpa-ONNX Streaming Zipformer 或流式 WebSocket ASR） | **P0 缺口**：实现 `SherpaStreamingAsrClient`（或本地流式 ASR 服务适配），稳定输出 80–160ms `Partial` / `Final` |
| **CosyVoice2-0.5B 24kHz PCM 流式合成与零静默回退** | 历史使用多引擎适配器（GPT-SoVITS / Local Qwen / DashScope / Edge-TTS）+ `TtsFallbackChain` | `voice_bridge.rs` + `prod_adapters.rs` 已实现 `CosyVoice2HttpClient`（`:19880/v1/tts/stream`）、4–6 字首包微切分、24kHz mono s16le 逐帧校验（960B = 20ms）与严格 Fail-Fast（零回退） | **P1 缺口**：对接 Dell G15 真实 `cosyvoice-tts.service :19880` 联调验证，补充声纹预编码 HTTP 适配器（`VoiceprintEncoder`） |
| **用户克隆音色 `identity.voice_profiles` 与 MinIO 资产缓存** | `router.py` 提供 `/enroll`、`/import-onnx`、`/download/{voice_id}`、`/delete`、`/preview`；`001_schema.sql` 已建 `identity.voice_profiles`（含 `ref_audio_uri`, `speaker_embedding_uri`, `status`） | `voice_bridge.rs` + `prod_adapters.rs` 已实现 `SpeakerPromptCache` 与 `MinioHttpPromptStore`，但 **`gateway-server` 未实现音色上传/克隆/试听/删除接口**，且 `MinioHttpPromptStore` 缺少 AWS SigV4 签名 | **P0 缺口**：补齐音色 CRUD/克隆/试听接口、PG 持久化、MinIO SigV4 读写与 Outbox 删除清理 |
| **前端通话界面 (`frontend/src/features/voice/`)** | 当前 `VoiceCallOverlay.tsx` 已完整实现 LiveKit 房间连接、10 种信令解码、30ms 本地淡出、TTFA/E2E 指标卡、静音/挂断与字幕归档 | 缺少**克隆音色管理入口**（录制/上传参考音频、查看克隆状态 `pending`/`ready`/`failed`、试听与删除）及异常时的明确重试提示 | **P1 缺口**：在设置或语音面板补充克隆音色管理 UI，严禁展示假音色 |

---

## 3. 数据模型与存储映射

### 3.1 PostgreSQL 表结构（基线 `deploy/migrations/001_schema.sql`）

1. **`identity.voice_profiles`**（用户私有克隆音色表）
   - `id uuid PRIMARY KEY DEFAULT gen_random_uuid()`
   - `user_id bigint NOT NULL`（逻辑外键 `identity.users.id`）
   - `model_id text NOT NULL`（逻辑外键 `model_catalog.models.id`，如本地 `cosyvoice2-0.5b`）
   - `name varchar(80) NOT NULL CHECK (length(btrim(name)) > 0)`
   - `upstream_voice_id text NOT NULL CHECK (length(btrim(upstream_voice_id)) > 0)`（对应 CosyVoice2 声纹 ID）
   - `ref_audio_uri text`（MinIO 原始参考音频 URI）
   - `speaker_embedding_uri text`（MinIO 预编码声纹特征 URI）
   - `status varchar(16) NOT NULL CHECK (status IN ('pending', 'ready', 'failed'))`
   - `created_at timestamptz NOT NULL DEFAULT now()`、`updated_at timestamptz NOT NULL DEFAULT now()`
   - 索引：`ix_voice_profiles_owner (user_id, created_at DESC)`、`ix_voice_profiles_owner_model (user_id, model_id)`
2. **`conversation.messages`**（语音轮次异步落盘）
   - 语音对话结束后将转写文本（`role = 'user'`）与助手回复（`role = 'assistant'`）写入明文消息表，`metadata` 记录 `{"channel": "voice", "turn_id": "...", "cancelled": false, "ttfa_ms": 420, "e2e_ms": 780}`，不阻塞实时音频推流。

### 3.2 MinIO Bucket 与对象路径规范

默认业务桶：`voice-prompts`（参考音频与预编码声纹特征，可通过 `MINIO_VOICE_BUCKET` 覆盖）。

| 资产类型 | URI / Object Key 规范 | 说明 |
| :--- | :--- | :--- |
| 用户克隆参考音频 | `minio://voice-prompts/refs/{user_id}/{voice_id}.wav` | 规范化为 24kHz mono s16le WAV（3–15s 清晰人声） |
| 预编码声纹特征 | `minio://voice-prompts/embeddings/{user_id}/{voice_id}.prompt.bin` | 由 CosyVoice2-0.5B 编码器一次生成，写入 MinIO 并热缓存至 `SpeakerPromptCache` |
| 端侧/本地 ASR 权重归档 | `minio://voice-assets/asr/{model_name}.zip` | 可选只读归档，不与用户私有音色混桶 |

### 3.3 Milvus Collection Schema

**无（强制禁止）**。语音模块严禁读取或写入任何 Milvus Collection；`VOICE_RAG_ENABLED = false` 为编译期不变量。

### 3.4 Redis 缓存 Key 规范

| Key 模式 | 数据结构 | TTL / 策略 | 用途 |
| :--- | :--- | :--- | :--- |
| `voice:rooms:user:{user_id}` | Set (`room_name`) | 600s 滑动续期 | 限制单用户并发活跃 LiveKit 房间数（默认 `<= 3`） |
| `voice:session:{session_id}` | Hash | 3600s | 记录房间绑定信息（`user_id`, `conversation_id`, `voice_id`, `model_id`, `room_name`），供 `voice-media` 加入房间时核验 |
| `ratelimit:voice-{op}:{user_id}` | String / ZSet | 60s | 限流 `session` / `enroll` / `preview` 操作 |
| `stream:session:revoked` | Redis Stream | `MAXLEN ~ 1000` | 会话撤销广播；`voice-media` 订阅后立即踢出已吊销用户的语音房间 |

---

## 4. Web & Android 统一接口契约

### 4.1 HTTP 控制面路由（`gateway-server`）

| 方法与路径 | 说明 | 请求体 / 参数 | 响应体 / 状态码 |
| :--- | :--- | :--- | :--- |
| `GET /api/voice/voices` | 获取当前用户真实可用克隆音色列表（零假音色） | 需 Bearer Token | `200`：`VoiceProfile[]`（仅返回 `status='ready'` 且资产完整的真实音色） |
| `GET /api/voice/config` | Android/Web 统一语音配置（可用音色与模型） | 需 Bearer Token | `200`：`{ default_voice, voices: VoiceProfile[], asr_models, tts_models }` |
| `POST /api/voice/sessions` | 创建 LiveKit 房间并签发 HS256 JWT 接入令牌 | `{ conversation_id, voice_id, model_id }` | `200`：`{ session_id, livekit_url, token, room_name, voice_id, output_sample_rate: 24000 }` |
| `POST /api/voice/profiles` | 上传参考音频创建用户私有克隆音色（`multipart/form-data`） | Form：`name`, `model_id`, `prompt_text`, `audio`（WAV/PCM，<=10MB） | `201`：`VoiceProfile`（编码完成后为 `ready`，失败为 `failed`） |
| `POST /api/voice/profiles/{voice_id}/preview` | 试听指定克隆音色（零静默回退） | `{ text?, speed? }` | `200 audio/pcm`（24kHz mono s16le）或 `503 TTS_UNAVAILABLE` |
| `DELETE /api/voice/profiles/{voice_id}` | 删除私有克隆音色（触发 Outbox 清理 MinIO） | 无 | `200`：`{ deleted: true }` |
| `GET /api/voice/webrtc/status` | 查询 LiveKit 与 `voice-media` 可用状态 | 需 Bearer Token | `200`：`{ enabled: boolean, url: string \| null, reason: string \| null }` |

### 4.2 LiveKit DataChannel 信令契约（10 种事件）

严格对齐 `contracts/proto/agent/v2/voice_signaling.proto` 与 `frontend/src/protocol/voice.ts`，支持 Protobuf JSON oneof 与显式 `{ seq, timestamp_ms, type, payload }` 两种线格式，`seq` 在单会话内单调递增（客户端丢弃 `seq < lastSeq` 的乱序包）：

| # | 事件类型 (`type`) | 方向 | Payload 字段 | 触发时机与客户端行为 |
| :---: | :--- | :---: | :--- | :--- |
| 1 | `session_ready` | S → C | `{ session_id, output_sample_rate: 24000 }` | `voice-media` 加入房间就绪，客户端进入 `listening` |
| 2 | `vad_state` | S → C | `{ speaking, amplitude, turn_complete_prob }` | 服务端 VAD 与语义端点检测状态（用于波形与轮次完成度指示） |
| 3 | `transcript_partial` | S → C | `{ turn_id, text }` | 单通道流式 ASR 80–160ms 增量字幕 |
| 4 | `transcript_final` | S → C | `{ turn_id, text }` | 端点确认后的最终用户转写，归档用户气泡并切入 `thinking` |
| 5 | `soft_pause` | S → C | `{ turn_id, fade_out_ms: 30 }` | 播报期检测到疑似人声，客户端 30ms 内将远端音频淡出至 `0.05` |
| 6 | `resume_playback` | S → C | `{ turn_id }` | 150ms 窗口内判定为噪声/附和词误触发，20ms 内恢复音量至 `1.0` |
| 7 | `hard_cancel` | S → C | `{ turn_id, reason }` | 确认真实打断，后端立刻 `CancellationToken::cancel()`，客户端 15ms 停播并标 `cancelled: true` |
| 8 | `assistant_token` | S → C | `{ turn_id, text }` | 纯对话 LLM 流式文本增量，客户端切入 `speaking` 渲染流式字幕 |
| 9 | `turn_done` | S → C | `{ turn_id, ttfa_ms, e2e_ms }` | 本轮 TTS 音频推送完毕，归档助手回复并更新 TTFA / E2E 延迟指标 |
| 10 | `error` | S → C | `{ code, message }` | 显式错误上报（如 `TTS_UNAVAILABLE`、`VOICE_NOT_FOUND`），绝不静默降级 |

- **客户端上行控制信令（C → S，经有界 `RoomCommandQueue`，容量 64）**：`{ type: "manual_barge_in" }`、`{ type: "speech_end" }`、`{ type: "switch_voice", voice_id }`（仅允许在 `listening` 态切换且校验音色真实存在）。

### 4.3 标准错误码

- `400 INVALID_AUDIO_CONTRACT`（非 24kHz/非单声道/非 s16le/含 MP3 `ID3` 帧头）
- `403 VOICE_RAG_FORBIDDEN` / `VOICE_TOOLS_FORBIDDEN`（触发语音纯对话红线）
- `404 VOICE_NOT_FOUND`（请求的 `voice_id` 不存在、非本人所有或状态非 `ready`，严禁回退）
- `409 VOICE_ROOM_LIMIT_EXCEEDED`（单用户并发房间数超过 3）
- `413 VOICE_AUDIO_TOO_LARGE`（参考音频超限）
- `503 TTS_UNAVAILABLE`（CosyVoice2-0.5B `:19880` 离线、超时、返回非 200 或空流，严禁回退）
- `503 LIVEKIT_UNAVAILABLE` / `ASR_UNAVAILABLE`

---

## 5. 关键流程、状态机与边界红线

### 5.1 目标代码文件拆分落点

| 层级 | 文件路径 | 职责 |
| :--- | :--- | :--- |
| Rust 媒体网关（新建） | `crates/voice-media/src/main.rs` | 独立二进制入口、LiveKit 房间调度、Redis 会话撤销监听与优雅关机 |
| Rust 媒体网关（新建） | `crates/voice-media/src/vad.rs` | 280ms 零堆分配 Pre-roll 环形缓冲、ONNX Silero VAD（32ms 窗）与自适应底噪 RMS+ZCR 回退 |
| Rust 媒体网关（新建） | `crates/voice-media/src/barge_in.rs` | 双阶段打断状态机（`SoftPause` 30ms → 150ms 确认 → `HardCancel` / `ResumePlayback`）与附和词快速门控 |
| Rust 媒体网关（新建） | `crates/voice-media/src/signaling.rs` | 10 种 `VoiceSignalingEvent` 编解码、单调 `seq` 分配与 `RoomCommandQueue` |
| Rust 媒体网关（新建） | `crates/voice-media/src/pipeline.rs` | 串联 `StreamingAsr` → `VoiceLlmScheduler` → `split_streaming_deltas` → `CosyVoice2Bridge` → 20ms（960B）LiveKit 音轨推送 |
| Rust 推理库（已有/补全） | `crates/ai-runtime/src/{voice_bridge,prod_adapters}.rs` | `VoiceLlmScheduler`、`CosyVoice2HttpClient`、`SpeakerPromptCache`、`SherpaStreamingAsrClient`（补齐）、`CosyVoice2PromptEncoder`（补齐） |
| Rust 控制面（补全） | `crates/gateway-server/src/{voice.rs,http.rs}` | 移除假音色与假令牌；实现 `identity.voice_profiles` CRUD、LiveKit HS256 JWT 签发与 MinIO SigV4 资产管理 |
| Web 前端 | `frontend/src/features/voice/{VoiceCallOverlay.tsx,voiceCallReducer.ts,voiceApi.ts,VoiceProfileManager.tsx}` | 保留既有通话覆盖层与 10 事件 Reducer，补齐克隆音色管理面板 |

### 5.2 全双工对话与双阶段打断状态机

```text
                       [session_ready]
  idle --> connecting -----------------> listening <--------------------------+
                                            |                                 |
                             (Silero VAD 起音 + 280ms preroll                 |
                              喂入单通道流式 ASR, 每 80-160ms                 |
                              发 transcript_partial)                          |
                                            |                                 |
                           (420ms 静音 / 语义端点完成 -> transcript_final)    |
                                            v                                 |
                                         thinking                             |
                                            |                                 |
                      (纯对话 LLM 首 4-6 字 -> CosyVoice2 24kHz PCM 首帧      |
                       + assistant_token)                                     |
                                            v                                 |
                  +--------------------> speaking -----(turn_done)------------+
                  |                         |                                 |
        (150ms 内未确认人声                  | (播报期 Silero 检测到人声         |
         或命中附和词规则 ->                 |  且 RMS >= 0.025 -> 发送         |
         resume_playback)                   |  soft_pause{fade_out_ms:30})    |
                  |                         v                                 |
                  +------------------- soft_paused                            |
                                            |                                 |
                       (持续人声 >= 120-150ms 或命中停播指令/实质插话)         |
                       --> CancellationToken::cancel()                        |
                       --> 丢弃未播 24kHz PCM 缓冲                             |
                       --> 发送 hard_cancel{reason} --------------------------+
```

### 5.3 显存与端到端延迟预算（Dell G15 生产节点基准）

| 阶段 / 组件 | 运行设备 | 显存 / 内存预算 | 目标延迟预算 | 说明 |
| :--- | :--- | :--- | :--- | :--- |
| WebRTC 上行 + 280ms Pre-roll + Silero VAD | CPU (`voice-media`) | `< 60 MB` RAM，0 VRAM | `< 10 ms` / 帧 | 32ms（512 采样点）步进，环形缓冲零堆分配 |
| 单通道流式 ASR（Streaming Zipformer） | CPU (`voice-media`) | `< 350 MB` RAM，0 VRAM | 80–160ms 出字，尾帧 `< 60ms` | 严禁 Two-Pass 停顿，释放 GPU 给 TTS |
| 语义端点检测（Turn Detection） | CPU (`voice-media`) | `< 50 MB` RAM，0 VRAM | `< 20 ms` | 与 ASR 末帧并行判定，计算 `turn_complete_prob` |
| 纯对话流式 LLM（无 RAG / 无 Tool） | 远端 API / 本地轻模型 | 0 本地 VRAM（云端） | TTFT `200–350 ms` | 空工具集，首 4–6 字立即喂给 TTS |
| CosyVoice2-0.5B 流式合成 (`:19880`) | Dell G15 GPU | `~2.2–2.8 GB` VRAM | TTFA `150–250 ms` | 复用 `SpeakerPromptCache` 预编码声纹，省去每次参考音频编码开销；原生 24kHz mono s16le（960B/20ms） |
| **总端到端首包延迟（TTFA / E2E）** | 全链路 | **GPU VRAM `<= 3.0 GB`** | **TTFA `< 650 ms`，E2E `< 900 ms`** | 双阶段打断硬取消响应 `< 50 ms`（`soft_pause` 30ms 淡出即刻生效） |

---

## 6. 验收标准与测试矩阵

| 测试层次 | 用例编号与场景 | 预期结果 |
| :--- | :--- | :--- |
| **单元测试 (`ai-runtime`)** | `UT-VOX-01`：`VoiceLlmScheduler` 拒绝 `voice_rag_enabled = true` 与上游 `LlmEvent::ToolCall` | 分别返回 `VoiceLlmError::RagForbiddenInVoice` 与 `ToolsForbiddenInVoice` |
| **单元测试 (`ai-runtime`)** | `UT-VOX-02`：`CancellationToken::cancel()` 中断进行中的 LLM 与 TTS 流 | 在下一 token / PCM chunk 边界立即返回 `Cancelled`，无后续回调 |
| **单元测试 (`ai-runtime`)** | `UT-VOX-03`：`split_streaming_deltas` 首包 4–6 字微切分与后续标点切分 | 首包严格落在 4–6 字符（优先标点），后续按标点或 24 字切分 |
| **单元测试 (`ai-runtime`)** | `UT-VOX-04`：`AudioChunk::validate_contract` 与 `CosyVoice2HttpClient` 零回退校验 | 拦截非 24kHz / 双声道 / 奇数字节 / `ID3` MP3 帧头；上游 HTTP 500 或空流时直接返回 `TtsError::Unavailable`，0 回退调用 |
| **单元测试 (`ai-runtime`)** | `UT-VOX-05`：`SpeakerPromptCache` 两级缓存命中（RAM → MinIO → Encoder）与 `get_cached` 缺失报错 | 命中热缓存 0 次 MinIO/Encoder 请求；不存在的 `voice_id` 返回 `TtsError::VoiceNotFound` |
| **单元测试 (`voice-media` + Web)** | `UT-VOX-06`：双阶段打断状态机与 `voiceCallReducer.test.ts` 10 种信令覆盖 | `soft_pause` 触发 30ms 淡出；误触发经 `resume_playback` 恢复；确认插话经 `hard_cancel` 停播并归档 `cancelled: true`；乱序 `seq` 被丢弃 |
| **集成测试 (`gateway-server`)** | `IT-VOX-01`：零假音色校验与克隆音色生命周期（创建 → MinIO 存储 → 列表查询 → 删除 Outbox 清理） | 数据库无就绪音色时 `/api/voice/voices` 不返回任何硬编码假音色；删除音色后 MinIO 参考音频与 `.prompt.bin` 均被清理 |
| **集成测试 (`gateway-server`)** | `IT-VOX-02`：`POST /api/voice/sessions` 签发标准 LiveKit HS256 JWT | 用 LiveKit Secret 验签通过，`video.roomJoin == true` 且 `video.room == room_name`；单用户第 4 个并发房间返回 `409` |
| **端到端验收 (LiveKit + Dell G15)** | `E2E-VOX-01`：Web/Android 建立通话 → 说一句话 → 接收 24kHz PCM 语音回复 | 实测 `TTFA < 650ms`、`E2E < 900ms`，字幕与语音同步，消息异步落盘 `conversation.messages` |
| **端到端验收 (双工打断与故障隔离)** | `E2E-VOX-02`：播报中说出“嗯嗯” vs 说出“等一下换个话题”；随后手动停止 `:19880` 服务再次对话 | “嗯嗯”仅短促淡出后恢复播报；“等一下换个话题”立刻 `hard_cancel` 并转入新轮次；停止 CosyVoice2 后前端显式弹出 `TTS_UNAVAILABLE` 错误，绝不出现其他音色声线 |
