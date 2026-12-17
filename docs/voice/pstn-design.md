# PSTN 代打电话与三方实时房间架构规范（SSOT）

> **版本**：2026-12-17（含多套第一人称分身档案、常用联系人与场景模板、实时提词 `whisper_hint`、LLM 开场白润色、5 张 PSTN 数据库表、未接通静音门控、接通后 16kHz 单声道录音 + RabbitMQ `q.pstn.recording` 异步 M4A 归档及时间轴联动回放基线）  
> **适用范围**：`crates/pstn-bridge`（含 `recorder.rs`）、`crates/voice-media/src/{pstn_policy,control_tags,rtc_control,rtc/*}`、`crates/gateway-server/src/domains/pstn/{http,persona_http,assets_http,assets_store,call_control_http,recording_http,recording_store,prompt,store,bridge_client,policy,summary}.rs`、`crates/gateway-server/src/infra/rabbitmq_worker/pstn_recording.rs`、Android 客户端（`PstnCallCoordinator` / `PstnAssetsController` / `PstnBridgeStatusController` / `PstnCallStateReducer` / `PstnRecordingPlayerController` / `PstnCallSetupSheet` / `PstnContactsPickerCard` / `PstnRecordingMiniPlayer` / `PstnCallReplaySheet` / `PstnCallMonitorOverlay` / `SettingsPstnSubPage`）  
> **演进路线**：Phase 1（`MockDriver` + 三方房间闭环）→ Phase 2（方案 B：`BluezHfpDriver` 车载蓝牙免提直连主力手机，当前生产基线）→ Phase 3（方案 A：`UsbVoLteModemDriver` 副卡 USB 4G 模组远程外呼）

---

## 1. 宿主机实测基线与设计红线

1. **`debian-g15` 硬件与蓝牙栈基线**：
   - 内核：`Linux 6.12 (Debian 13 x86_64)`，板载 Intel Alder Lake-P CNVi 蓝牙控制器（`hci0`，`btintel` / `btusb`，`rfkill` 未阻塞）。
   - 系统蓝牙服务：`bluez 5.82`（`bluetooth.service`），**不安装** `pulseaudio-module-bluetooth`，避免无头 SSH 环境下桌面音频会话抢占或断开 SCO 语音链路。
   - **HFP-HF 直连架构**：`pstn-bridge` 直接通过 D-Bus 向 `org.bluez.ProfileManager1` 注册 HFP-HF（UUID `0000111e-0000-1000-8000-00805f9b34fb`）及可选配对 `org.bluez.Agent1`，直接持有 `RFCOMM` AT 控制套接字与内核 `AF_BLUETOOTH / SOCK_SEQPACKET / BTPROTO_SCO`（`BT_DEFER_SETUP` 动态协商 **16kHz mSBC 宽带语音** `BT_VOICE_TRANSPARENT` + BlueZ `libsbc` + `spandsp` PLC 丢包隐藏，并自动回退 **8kHz CVSD** `BT_VOICE_CVSD_16BIT`），零桌面音频守护进程依赖。
2. **业务与发版安全红线**：
   - 所有新增源码单文件严格 `<= 650` 行；数据库零物理外键；网关与运维侧**零后台定时轮询探活**（按需查询 `/api/pstn/status` + DataChannel 实时状态推送）；`pstn-bridge` 默认禁止蓝牙初始化失败时静默退化 `MockPstnDriver`（生产强制 `PSTN_DRIVER_STRICT=true`，仅显式 `PSTN_DRIVER=mock` 或 `PSTN_ALLOW_MOCK_FALLBACK=true` 允许模拟）；`/api/pstn/calls/prepare` 与 `/api/pstn/calls/start` 均执行 PostgreSQL 持久化保号频控（2 通/分、12 通/时），防重启绕过。
   - 主干 `main` 云端构建统一由 `.github/workflows/server-release.yml` 打包 `gateway-server` / `voice-media` / `pstn-bridge` 与前端产物并发布至 `server-latest`，宿主机由 `deploy-from-release.sh` 校验并原子切换（校验失败自动回滚）。
   - Android 客户端对 `/api/pstn/status` 返回 `404` 执行静默特性降级，确保后端未启用 PSTN 能力时客户端常规聊天与语音通话 100% 正常。

---

## 2. 三方 LiveKit 房间拓扑与单手机蓝牙防串音机制

每通代打电话创建一个独立 LiveKit 房间（`pstn-<call_id>`），包含 3 个参与者：

1. **`pstn-gateway`（`crates/pstn-bridge` 进程，`:18203`）**：
   - 上行发布 `pstn-uplink`（16kHz mono PCM：经 Google WebRTC 官方 `AudioProcessingModule` 的 AEC3 回声消除 + NS 降噪 + HPF 高通 + AGC 自动增益处理后的电话对端人声，`PSTN_AEC_DELAY_MS` 默认 `40ms`；mSBC 模式下 16kHz 零重采样直通，CVSD 回退模式下经 WebRTC `AudioResampler` 10ms 分帧多相 Sinc 重采样 `8kHz -> 16kHz`）。**未接通静音门控（驱动无关）**：在收到 `DriverEvent::Active` 前，上下行统一泵入静音帧，拦截回铃音与早媒体且维持 WebRTC 轨道就绪；振铃超过 `55 s`（`MAX_UNANSWERED_DURATION`）自动挂断并标记 `failed`（`no_answer_timeout`）。
   - 下行订阅房间内的 `agent-*`（AI 克隆音色轨）与 `user-*`（App 内人工接管麦克风轨），混音限幅后按协商编解码（mSBC 16kHz 直通或 CVSD 经 WebRTC `AudioResampler` 降采样为 `8kHz`）按硬件时钟同步泵入电话上行。
   - 监听 DataChannel 控制帧（`send_dtmf`、`hangup_call`、`human_takeover`）并通过唯一幂等收口 `finalize_call()` 统一处理所有终态出口（挂断、超时、失败、断连）：广播 `hangup_call` 与 `call_state`（留 `80ms` flush 窗口），封口接通后单声道 WAV 录音（未接通零落盘，不录彩铃与运营商提示音），并向网关上报真实接通时长与临时 WAV 路径。接通瞬间另异步回调 `/api/pstn/internal/call-answered` 记精确 `answered_at` 以对齐双端字幕时间戳。
2. **`agent-<session_id>`（`crates/voice-media` 进程，`:18201`）**：
   - `JoinSessionRequest` 指定 `call_mode = "pstn_outbound"`、`target_audio_identity = "pstn-gateway"`、`system_prompt_override` 与 `opening_line`。
   - **严格音轨过滤与单调生命周期门控（`pstn_policy::PstnCallLifecycleGate`）**：仅对 `participant.identity() == "pstn-gateway"` 启动 `spawn_uplink_audio_pipeline`，忽略旁听端音轨；外呼模式下**强制禁用 `try_greeting_fast_path`**。生命周期门控严格按 `Unanswered -> Active -> Ended` 单调转移：未接通或已结束时 `uplink` 与 `turn_executor` 均拒绝入帧与触发回复；收到 `hangup_call` 或目标参与者离房立即 `mark_ended()` → `HardCancel` → `session_cancel.cancel()` 毫秒级停播退房。
   - **运营商失败播报自动挂断（`pstn_policy::detect_carrier_failure_prompt`）**：若运营商将“暂时无人接听 / 电话已关机 / 正在通话中 / 暂时无法接通 / 空号 / 停机 / `subscriber you dialed`”等提示按已接通下发，ASR 命中后立即阻断 LLM、停播并下发 `hangup_call(reason="carrier_no_answer")`。
   - **流式控制标签拦截（`ControlTagStreamFilter`）**：在 LLM `delta` 进入本地 GPU TTS 网关 `bistream_tx`、`ClauseSplitter`、`AssistantToken` 字幕及数据库落库**之前**拦截 `[DTMF:0-9*#]` 与 `[END_CALL]` / `[END_CALL:<reason>]`（如 `carrier`、`voicemail`、`completed`），严禁将控制标签送入 TTS 朗读。检测到 `[END_CALL]` 时待当前告别语播报排空后延迟 400ms 下发 `hangup_call`。
3. **`user-<user_id>`（Android / Web 监看与接管端）**：
   - **默认实时旁听与硬件细节透明（`PstnLiveKitObserver` + `PstnCallStateReducer`）**：Android 端用户界面屏蔽底层硬件通道细节（不暴露蓝牙/备用机切换，亦无手动拨号盘）；进入通话监看页默认开启实时旁听（`monitorAudioEnabled = true`，左下角圆形音量键可一键静音），并通过 `PstnWhisperInputBar` + `Pcm16kRecorder` 支持文字及「按住说话」SenseVoice 转写耳语提词（`POST /api/voice/transcribe`）。所有 DataChannel 事件统一经零依赖纯函数 `PstnCallStateReducer` 归约：一旦进入 `ended` / `failed` / `idle` 终态，立即清空流式字幕缓冲并丢弃任何延迟到达的残余字幕/Token。
   - **一键 App 内真身接管（`human_takeover`，`release_sco = false`）**：
     - 收到 `human_takeover(active=true, release_sco=false)` 时，`voice-media` 立即 `HardCancel` 当前播报并进入纯转写静默态（仅推送对方 ASR 字幕，不触发 LLM）；
     - `pstn-bridge` 保持后端电话通道（蓝牙 SCO 或后续 USB VoLTE UAC）持续连接不断开，App 直接开启当前手机 LiveKit 麦克风实时对讲，交回 AI 时仅闭麦恢复 AI 对话（零重连、零炸麦，后续切换 USB 4G VoLTE 模组客户端零改动）；后端 `POST /api/pstn/calls/takeover` 仍保留可选 `release_sco` 参数兼容旧调试路径。

---

## 3. `PstnDriver` 统一硬件抽象（方案 B → 方案 A 零废弃演进）

```rust
#[async_trait]
pub trait PstnDriver: Send + Sync {
    fn driver_kind(&self) -> &'static str; // "bluez_hfp" | "usb_modem" | "mock"
    async fn status(&self) -> DriverStatus;
    async fn set_pairable(&self, enabled: bool, duration_secs: u32) -> Result<DriverStatus, String>;
    async fn dial(&self, phone_number: &str, event_tx: mpsc::Sender<DriverEvent>) -> Result<CallMediaChannels, String>;
    async fn send_dtmf(&self, digit: char) -> Result<(), String>;
    async fn set_audio_takeover(&self, release_to_handset: bool) -> Result<(), String>;
    async fn hangup(&self) -> Result<(), String>;
}
```

- **方案 B（`BluezHfpDriver`）**：RFCOMM 执行 HFP 1.7 SLC 握手（`AT+BRSF=159` → `AT+BAC=1,2` → `AT+CIND=?` 动态解析指标序号 → `AT+CIND?` → `AT+CMER=3,0,0,1` → `AT+CMEE=1` → `AT+NREC=0`），通过 `+BCS:1/2` 动态切换 **16kHz mSBC 宽带语音**（`BT_VOICE_TRANSPARENT` + `libsbc` + `spandsp` PLC）与 **8kHz CVSD**（`BT_VOICE_CVSD_16BIT`）；使用 `ATD<num>;`、`AT+VTS=<d>`、`AT+CHUP` 控制通话，通过 `+CIEV` 精确捕获 `ringing`（`callsetup=3`）与 `active`（`call=1`）。
- **方案 A（`UsbModemDriver`，预留接口）**：串口 `/dev/ttyUSB*` 执行 `ATD<num>;`、`AT+CLCC`、`AT+VTS`、`ATH`，音频走 Linux ALSA UAC 16kHz PCM。

---

## 4. 接口与信令扩展清单

### 4.1 `gateway-server` 对外与内部接口（仅 `GET` / `POST`）

| 方法与路径 | 鉴权 | 说明 |
| :--- | :---: | :--- |
| `GET /api/pstn/status` | Bearer JWT | 按需查询 `pstn-bridge` 在线状态、驱动类型、蓝牙配对手机名称、HFP 就绪状态及当前活跃通话 |
| `GET /api/pstn/persona` / `POST /api/pstn/persona` | Bearer JWT | 读取或保存当前用户的默认第一人称代打分身档案（兼容单分身入口） |
| `GET /api/pstn/personas` / `POST /api/pstn/personas` / `POST /api/pstn/personas/delete` | Bearer JWT | 管理当前用户的多套第一人称代打分身档案（增改查删、切换默认分身） |
| `GET /api/pstn/templates` / `POST /api/pstn/templates` / `POST /api/pstn/templates/delete` | Bearer JWT | 管理高频外呼场景模板（目标模板、开场白模板、补充说明） |
| `GET /api/pstn/contacts` / `POST /api/pstn/contacts` / `POST /api/pstn/contacts/delete` | Bearer JWT | 管理常用外呼联系人档案（关系标签、专属备注、偏好分身、外呼次数统计） |
| `GET /api/pstn/calls` | Bearer JWT | 查询当前用户的历史外呼记录（`conversation.pstn_calls`，含 `recording_status` / `recording_duration_ms` / `recording_size_bytes`） |
| `GET /api/pstn/calls/by-thread/{thread_id}` | Bearer JWT | 按归档对话 `thread_id` 查询对应最近一通外呼记录（供聊天气泡内嵌迷你播放器绑定） |
| `GET /api/pstn/calls/{call_id}/replay` | Bearer JWT | 返回通话摘要及带相对 `offset_ms` 时间戳的双端对话/耳语/DTMF/接管事件时间轴（历史无事件记录自动回退会话消息估算） |
| `GET /api/pstn/calls/{call_id}/recording` | Bearer JWT | 鉴权归属校验并流式返回 MinIO 中的通话录音（支持 HTTP `Range: bytes=...` `206 Partial Content` 拖动跳转；转码中返回 `202`） |
| `POST /api/pstn/bluetooth/pair` | Bearer JWT | 开启/关闭 G15 蓝牙 60 秒可发现与自动确认配对窗口 |
| `POST /api/pstn/calls/prepare` | Bearer JWT | 校验号码合规与频控，结合用户分身档案调用快速模型润色第一人称口语开场白（超时自动回退第一人称模板），写入 `conversation.pstn_calls` 草稿并返回 HITL 确认单 |
| `POST /api/pstn/calls/start` | Bearer JWT | 校验已审批 `proposal_id`（支持重启后从数据库恢复未过期草稿），按 4 层结构（L1 控制协议 + L2 `system_prompts["pstn_outbound"]` + L3 个人分身档案 + L4 本次目标/补充说明/开场白）拼装 System Prompt 并记录快照，调度 `voice-media` 与 `pstn-bridge` 进房拨号 |
| `POST /api/pstn/calls/takeover` | Bearer JWT | 切换「我来接管 / 交回 AI」（支持 `release_sco`，客户端固定传 `false` 保持线路不断连并由 App 麦克风直连房间对讲） |
| `POST /api/pstn/calls/dtmf` | Bearer JWT | 发送分机号/IVR 按键（`0-9`, `*`, `#`）并记入 `dtmf_history` 与事件时间线 |
| `POST /api/pstn/calls/whisper` | Bearer JWT | 通话中发送实时提词/转述指令（同步转发 DataChannel `whisper_hint` 至 `voice-media` 并写入 `conversation.pstn_call_events`） |
| `POST /api/pstn/calls/hangup` | Bearer JWT | 立即挂断当前电话、通知 `voice-media` 离房；正常时由 `pstn-bridge` 回调 `/api/pstn/internal/call-ended` 携带真实接通时长归档（仅在桥接不可达时由网关兜底归档） |
| `POST /api/pstn/internal/call-answered` | `X-Internal-Secret` | 内部回环回调：接通瞬间写入 `conversation.pstn_calls.answered_at`，对齐字幕 `offset_ms` 偏移 |
| `POST /api/pstn/internal/call-ended` | `X-Internal-Secret` | 内部回环回调：接收 `pstn-bridge` 上报的终态（`ended`/`failed`）、结束原因、真实 `duration_ms` 与可选 `recording_wav_path`，秒级幂等写入文字归档并经 Outbox 投递 `q.pstn.recording` 异步 `ffmpeg` 转码 M4A 上传 MinIO（完成后向 `stream:chat:{thread_id}` 推送 `pstn_recording_ready`） |

### 4.2 DataChannel 新增事件与指令

- **下行 `VoiceSignalingEvent`（Proto3 oneof 编号 `21`, `22`）**：
  - `call_state` (`21`)：`{ call_id, state, phone_number, contact_name, driver, reason, duration_ms }`
  - `dtmf_sent` (`22`)：`{ call_id, digit }`
- **上行 `ClientControlCommand`**：
  - `call_active`：`{ "type": "call_active", "opening_line"?: string }`
  - `human_takeover`：`{ "type": "human_takeover", "active": bool }`
  - `send_dtmf`：`{ "type": "send_dtmf", "digits": string }`
  - `whisper_hint`：`{ "type": "whisper_hint", "text": string, "speak_now": bool }`
  - `hangup_call`：`{ "type": "hangup_call", "reason"?: string }`

### 4.3 数据库持久化模型（零物理外键，全幂等 DDL）

- `identity.user_pstn_personas`：用户代打分身档案（支持每人多套人设，默认单套 `is_default = true`）
- `identity.pstn_contacts`：常用外呼联系人档案（关系标签、专属备注、偏好分身、外呼次数统计）
- `identity.pstn_call_templates`：高频外呼场景模板（目标模板、开场白模板、补充说明）
- `conversation.pstn_calls`：外呼全生命周期主表（确认单草稿、真实拨号、`system_prompt_snapshot` 快照、接通时长、结束原因、通话总结）
- `conversation.pstn_call_events`：通话过程时间线（对方 ASR、AI 发言、`whisper_hint` 实时提词、DTMF 按键、接管切换与状态流转）

---

## 5. 风控与保号规范

1. **紧急与特服号码硬拦截**：服务端编译期硬编码拒绝 `110`, `119`, `120`, `122`, `911`, `999`, `12110`, `12345` 等紧急/政务号码（不可通过配置关闭）。
2. **强制人工确认（HITL）**：任何外呼必须先经 `/api/pstn/calls/prepare` 生成一次性 `proposal_id` 并由用户在客户端显式点击「确认拨打」，严禁大模型静默自动拨号。
3. **防封号频控（保号策略）**：限制单用户每分钟最多发起 `2` 通、每小时最多 `12` 通外呼，单通电话最大时长硬上限 `15` 分钟（超时自动礼貌挂断），防止异常死循环占线或触发运营商高频外呼风控。
