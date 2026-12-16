# PSTN 代打电话与三方实时房间架构规范（SSOT）

> **版本**：2026-12-16（含 Phase 0.5 审核修正基线）  
> **适用范围**：`crates/pstn-bridge`、`crates/voice-media`、`crates/gateway-server/src/domains/pstn`、`frontend/`、Android 客户端  
> **演进路线**：Phase 1（`MockDriver` + 三方房间闭环）→ Phase 2（方案 B：`BluezHfpDriver` 车载蓝牙免提直连主力手机）→ Phase 3（方案 A：`UsbVoLteModemDriver` 副卡 USB 4G 模组远程外呼）

---

## 1. 宿主机实测基线与设计红线

1. **`debian-g15` 硬件与蓝牙栈基线**：
   - 内核：`Linux 6.12 (Debian 13 x86_64)`，板载 Intel Alder Lake-P CNVi 蓝牙控制器（`hci0`，`btintel` / `btusb`，`rfkill` 未阻塞）。
   - 系统蓝牙服务：`bluez 5.82`（`bluetooth.service`），**不安装** `pulseaudio-module-bluetooth`，避免无头 SSH 环境下桌面音频会话抢占或断开 SCO 语音链路。
   - **HFP-HF 直连架构**：`pstn-bridge` 直接通过 D-Bus 向 `org.bluez.ProfileManager1` 注册 HFP-HF（UUID `0000111e-0000-1000-8000-00805f9b34fb`）及可选配对 `org.bluez.Agent1`，直接持有 `RFCOMM` AT 控制套接字与内核 `AF_BLUETOOTH / SOCK_SEQPACKET / BTPROTO_SCO`（`BT_VOICE_CVSD_16BIT` 8kHz `s16le` 硬件编解码）同步双向语音套接字，零桌面音频守护进程依赖。
2. **业务与发版安全红线**：
   - 所有新增源码单文件严格 `<= 650` 行；数据库零物理外键；网关与运维侧**零后台定时轮询探活**（按需查询 `/api/pstn/status` + DataChannel 实时状态推送）。
   - 非 `main` 分支云端构建强制发布至独立 Pre-release Tag `server-pstn-dev`，严禁覆写 `server-latest`；宿主机保留 `~/agent-react-deploy/restore-main-baseline.sh`（原子恢复 `rust-current`、`rust-runtime.env` 与 `/srv/agent-react-web`）。
   - Android 客户端对 `/api/pstn/status` 返回 `404` 执行静默特性降级，确保后端切回 `main` 基线时客户端常规聊天与语音通话 100% 正常。

---

## 2. 三方 LiveKit 房间拓扑与单手机蓝牙防串音机制

每通代打电话创建一个独立 LiveKit 房间（`pstn-<call_id>`），包含 3 个参与者：

1. **`pstn-gateway`（`crates/pstn-bridge` 进程）**：
   - 上行发布 `pstn-uplink`（16kHz mono PCM：经高通去直流、NLMS 回声抵消与 `8kHz -> 16kHz` 重采样后的电话对端人声）。
   - 下行订阅房间内的 `agent-*`（AI 克隆音色轨）与 `user-*`（远程人工接管轨，仅在非同机蓝牙方案 A/Mock 下启用），混音限幅后按 SCO `mtu` 时钟同步泵入电话上行。
   - 监听 DataChannel 控制帧（`send_dtmf`、`hangup_call`、`human_takeover`），并向房间广播 `call_state`（`dialing` → `ringing` → `active` → `human_takeover` → `ended` / `failed`）与 `dtmf_sent`。
2. **`agent-<session_id>`（`crates/voice-media` 进程）**：
   - `JoinSessionRequest` 指定 `call_mode = "pstn_outbound"`、`target_audio_identity = "pstn-gateway"`、`system_prompt_override` 与 `opening_line`。
   - **严格音轨过滤**：仅对 `participant.identity() == "pstn-gateway"` 启动 `spawn_uplink_audio_pipeline`，忽略旁听端音轨；外呼模式下**强制禁用 `try_greeting_fast_path`**，防止对方说“喂，你好”时误触发通用助手问候语。
   - **流式控制标签拦截（`ControlTagStreamFilter`）**：在 LLM `delta` 进入 `qwen3_tts` `bistream_tx`、`ClauseSplitter`、`AssistantToken` 字幕及数据库落库**之前**拦截 `[DTMF:0-9*#]` 与 `[END_CALL]`，严禁将控制标签送入 TTS 朗读。检测到 `[END_CALL]` 时待当前告别语播报排空后延迟 400ms 下发 `hangup_call`。
3. **`user-<user_id>`（Android / Web 监看与接管端）**：
   - **同机蓝牙防抢占设计（关键）**：在方案 B（主力手机既拨打蜂窝电话连 G15 蓝牙，又打开 App 监看）下，Android 端使用独立的 `PstnLiveKitObserver`（基于 `NoAudioHandler` + `MediaAudioType`，默认远端音量 `0f` 静音看双端实时字幕，不开启本地麦克风、不触碰 `AudioManager.MODE_IN_COMMUNICATION`，彻底杜绝抢占蜂窝蓝牙 SCO 或产生回声环路）。
   - **一键真身接管（`human_takeover`）**：
     - 收到 `human_takeover(active=true)` 时，`voice-media` 立即 `HardCancel` 当前播报并进入纯转写静默态（仅推送对方 ASR 字幕，不触发 LLM）；
     - 在 **方案 B（`bluez_hfp`）** 下，`pstn-bridge` 主动释放蓝牙 SCO 音频连接（保持 RFCOMM 通话状态监听），Android 系统原生在 `<50ms` 内自动将蜂窝通话切回手机自身听筒/免提，用户直接用手机原生通话无延迟沟通；点「交回 AI」时重新建立 SCO 连接恢复 AI 对话；
     - 在 **方案 A / Mock** 下，App 开启 LiveKit 本地麦克风与扬声器通过 WebRTC 远程接管通话。

---

## 3. `PstnDriver` 统一硬件抽象（方案 B → 方案 A 零废弃演进）

```rust
#[async_trait]
pub trait PstnDriver: Send + Sync {
    fn driver_kind(&self) -> &'static str; // "bluez_hfp" | "usb_modem" | "mock"
    async fn status(&self) -> DriverStatus;
    async fn set_pairable(&self, enabled: bool, duration_secs: u32) -> Result<DriverStatus, String>;
    async fn dial(&self, phone_number: &str, event_tx: mpsc::Sender<DriverEvent>) -> Result<Box<dyn CallMediaIo>, String>;
    async fn send_dtmf(&self, digit: char) -> Result<(), String>;
    async fn set_audio_takeover(&self, release_to_handset: bool) -> Result<(), String>;
    async fn hangup(&self) -> Result<(), String>;
}
```

- **方案 B（`BluezHfpDriver`）**：RFCOMM 执行 HFP 1.7 SLC 握手（`AT+BRSF` → `AT+CIND=?` 动态解析指标序号 → `AT+CIND?` → `AT+CMER=3,0,0,1` → `AT+CMEE=1`），使用 `ATD<num>;`、`AT+VTS=<d>`、`AT+CHUP` 控制通话，通过 `+CIEV` 精确捕获 `ringing`（`callsetup=3`）与 `active`（`call=1`），音频走 `BTPROTO_SCO` 8kHz `s16le` 同步收发。
- **方案 A（`UsbModemDriver`，预留接口）**：串口 `/dev/ttyUSB*` 执行 `ATD<num>;`、`AT+CLCC`、`AT+VTS`、`ATH`，音频走 Linux ALSA UAC 16kHz PCM。

---

## 4. 接口与信令扩展清单

### 4.1 `gateway-server` 对外接口（仅 `GET` / `POST`，强制 Bearer JWT）

| 方法与路径 | 说明 |
| :--- | :--- |
| `GET /api/pstn/status` | 按需查询 `pstn-bridge` 在线状态、驱动类型、蓝牙配对手机名称、HFP 就绪状态及当前活跃通话 |
| `POST /api/pstn/bluetooth/pair` | 开启/关闭 G15 蓝牙 60 秒可发现与自动确认配对窗口（仅管理员或本人可用） |
| `POST /api/pstn/calls/prepare` | 校验号码合规（拦截 110/119/120/122/999 等紧急特服号及高频呼出限流），创建外呼审批单并返回 HITL 确认载荷（号码、联系人、任务目标、开场白、克隆音色） |
| `POST /api/pstn/calls/start` | 校验已审批 `proposal_id`，创建绑定外呼专属 System Prompt 的会话、签发三方 LiveKit Token，调度 `voice-media` 与 `pstn-bridge` 进房并发起真实拨号 |
| `POST /api/pstn/calls/takeover` | 切换「我来接管 / 交回 AI」（同步广播 DataChannel `human_takeover` 并通知 `pstn-bridge` 切换 SCO 路由） |
| `POST /api/pstn/calls/dtmf` | 发送分机号/IVR 按键（`0-9`, `*`, `#`） |
| `POST /api/pstn/calls/hangup` | 立即挂断当前电话、离开房间并在会话内归档通话摘要 |

### 4.2 DataChannel 新增事件与指令

- **下行 `VoiceSignalingEvent`（Proto3 oneof 编号 `21`, `22`）**：
  - `call_state` (`21`)：`{ call_id, state, phone_number, contact_name, driver, reason, duration_ms }`
  - `dtmf_sent` (`22`)：`{ call_id, digit }`
- **上行 `ClientControlCommand`**：
  - `call_active`：`{ "type": "call_active", "opening_line"?: string }`
  - `human_takeover`：`{ "type": "human_takeover", "active": bool }`
  - `send_dtmf`：`{ "type": "send_dtmf", "digits": string }`
  - `hangup_call`：`{ "type": "hangup_call", "reason"?: string }`

---

## 5. 风控与保号规范

1. **紧急与特服号码硬拦截**：服务端编译期硬编码拒绝 `110`, `119`, `120`, `122`, `911`, `999`, `12110`, `12345` 等紧急/政务号码（不可通过配置关闭）。
2. **强制人工确认（HITL）**：任何外呼必须先经 `/api/pstn/calls/prepare` 生成一次性 `proposal_id` 并由用户在客户端显式点击「确认拨打」，严禁大模型静默自动拨号。
3. **防封号频控（保号策略）**：限制单用户每分钟最多发起 `2` 通、每小时最多 `12` 通外呼，单通电话最大时长硬上限 `15` 分钟（超时自动礼貌挂断），防止异常死循环占线或触发运营商高频外呼风控。
