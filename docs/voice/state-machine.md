# 实时语音状态机、打断与双信号判停规范（SSOT）

> **权威基线**：`frontend/src/features/conversations/voice/{voiceCallReducer,voiceTurnGate}.ts`、`crates/voice-media/src/{turn.rs,turn_detector.rs,truncation.rs,denoiser.rs,asr_pipeline/*,vad_silero.rs}`、`crates/voice-media/src/rtc/{uplink.rs,uplink_asr.rs,turn_executor/*}`  
> **配套专题**：[全链路语音架构](./architecture.md) · [语音通信协议规范](./protocol.md)

---

## 1. 双端同构 9 态客户端状态机（Web & Android）

Web（`voiceCallReducer.ts`）与 Android 端共享完全一致的 **9 态纯函数派生状态机**，零 DOM / SDK 副作用。状态优先级严格按以下顺序自上而下归约（`deriveVoiceCallPhase`）：

```text
off > connecting > reconnecting > muted > checking_barge_in > speaking > thinking > listening_active > listening_idle
```

```mermaid
stateDiagram-v2
    [*] --> off
    off --> connecting : START_CONNECTING
    connecting --> listening_idle : SET_CONNECTION_PHASE(active) / session_ready
    connecting --> off : HANG_UP / error

    listening_idle --> listening_active : VadState(speaking=true)
    listening_active --> listening_idle : VadState(speaking=false) [短噪声回落/滤噪]
    listening_active --> thinking : transcript_final / turn_start (aiStreaming=true)
    listening_idle --> thinking : text_turn / turn_start

    thinking --> speaking : 首包音频播放 (aiPlaying=true)
    thinking --> checking_barge_in : soft_pause (aiStreaming=true)
    speaking --> checking_barge_in : soft_pause (30ms 淡出)

    checking_barge_in --> speaking : resume_playback (咳嗽/噪声误触)
    checking_barge_in --> listening_active : hard_cancel / INTERRUPT + VadState(speaking=true)
    checking_barge_in --> listening_idle : hard_cancel / INTERRUPT + VadState(speaking=false)

    speaking --> listening_idle : turn_done (aiStreaming=false & aiPlaying=false)

    listening_idle --> muted : SET_MUTED(true)
    listening_active --> muted : SET_MUTED(true) [强置 userSpeaking=false]
    muted --> listening_idle : SET_MUTED(false)

    listening_idle --> reconnecting : RECONNECTING [清空所有活跃态]
    speaking --> reconnecting : RECONNECTING
    thinking --> reconnecting : RECONNECTING
    reconnecting --> listening_idle : RECONNECTED

    reconnecting --> off : HANG_UP
    muted --> off : HANG_UP
    speaking --> off : HANG_UP
    thinking --> off : HANG_UP
    listening_active --> off : HANG_UP
    listening_idle --> off : HANG_UP
```

### 1.1 状态派生优先级与权威真相源

| 优先级 | 状态 (`VoiceCallPhaseState`) | 触发条件 | 说明 |
| :---: | :--- | :--- | :--- |
| 1 | `off` | `connectionPhase === 'off'` | 未通话或已挂断，全部实时标志位清零 |
| 2 | `connecting` | `connectionPhase === 'connecting'` | 正在换取令牌并连接 LiveKit 房间 |
| 3 | `reconnecting` | `connectionPhase === 'reconnecting'` | 弱网重连中，强制清零 `userSpeaking / aiStreaming / aiPlaying / checkingBargeIn` |
| 4 | `muted` | `muted === true` | 本地麦克风静音，强置 `userSpeaking = false` |
| 5 | `checking_barge_in` | `checkingBargeIn === true` | 收到 `soft_pause`，正在 150ms 窗口内确认是否真实打断 |
| 6 | `speaking` | `aiPlaying === true` | 助手语音正在播放 |
| 7 | `thinking` | `aiStreaming === true` | 助手轮次已启动、正在生成首句或等待首包音频 |
| 8 | `listening_active` | `userSpeaking === true` | 服务端 `VadState.speaking == true`，正在采集用户有效语音 |
| 9 | `listening_idle` | 其余活跃连接态 | 通话已连接，静默等待用户开口 |

- **服务端 `VadState` 为唯一 `userSpeaking` 真相源**：前端禁止基于本地麦克风音量自行猜测 `userSpeaking`。`voice-media` 的 `uplink.rs` 根据 `pipeline.is_turn_active()` 状态跳变**立即**推送 `VadState`，稳态下以约 `10Hz`（100ms 节流）推送 `amplitude` 驱动声波动画。

---

## 2. `VoiceTurnGate` 轮次门控（防打断串帧）

Web（`voiceTurnGate.ts`）与 Android 同构实现 `VoiceTurnGate`，解决打断后网络在途旧轮次残帧污染新一轮状态机或字幕的问题：

- **解锁 (`onTurnStart(turnId)`)**：收到服务端 `turn_start` 时重置 `interrupted = false` 并绑定 `activeTurnId`。
- **打断屏蔽 (`interrupt` / `hardCancel`)**：本地主动打断或收到有效 `hard_cancel` 时，将当前 `turnId` 记入 `blockedTurnId`，置位 `interrupted = true` 并清空 `activeTurnId`。在下一个 `turn_start` 到达之前，所有属于旧轮次或在途的 `assistant_token`、`soft_pause`、`resume_playback`、`turn_done` 全部被 `shouldAccept()` 丢弃。
- **永不拦截集合 (`NEVER_BLOCKED_EVENTS`)**：`vad_state`、`transcript_partial`、`transcript_final`、`session_ready`、`turn_start`、`error` 始终放行，确保用户侧聆听状态与新轮次入口永远不被门控卡死。
- **轮次结束 (`onDone`) & 重置 (`reset`)**：校验 `turn_done` 归属当前有效 `activeTurnId` 后释放；断线或重连时彻底清空门控状态。

---

## 3. 两阶段自然打断状态机（`BargeInController`）

位于 `crates/voice-media/src/turn.rs`，每 20ms 音频帧驱动一次 `on_frame(frame_ms, speech_detected, asr_token_confirmed)`，在避免机械误打断与保证极速响应之间取得平衡。

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Speaking : start_speaking() [playback.is_speaking()==true]
    Speaking --> Idle : finish_speaking() [播报自然结束]

    Speaking --> SoftPaused : speech_detected=true\n下发 soft_pause(fade_out_ms=30)\n本地 30ms 淡出
    Speaking --> Idle : asr_token_confirmed=true\n直接下发 hard_cancel

    SoftPaused --> Speaking : !speech_detected && !asr_token_confirmed\n(<150ms 咳嗽/噪声结束)\n下发 resume_playback 恢复播报
    SoftPaused --> Idle : elapsed_ms >= 150ms 或 asr_token_confirmed=true\n下发 hard_cancel(reason="user_barge_in")\n触发 CancellationToken + 清空 PlaybackBuffer
```

### 核心参数与设计不变量

| 参数 / 不变量 | 数值 / 规则 | 作用 |
| :--- | :--- | :--- |
| `soft_pause_fade_ms` | `30 ms` | 检测到疑似人声时立刻对远端播报执行 30ms 平滑淡出，零爆音 |
| `hard_cancel_confirm_ms` | `150 ms` | 持续语音达到 150ms 或后台 Paraformer 确认出非空 ASR Token 即升级为 `HardCancel` |
| **咳嗽 / 短噪声恢复** | `< 150 ms` 且无 ASR Token | 语音中断后立即恢复 `Speaking` 并发送 `resume_playback`，不丢失当前回复 |
| **附和词吞咽 & 打断上下文截断** | `turn.rs` + `truncation.rs` | 播报期短促附和词（如「嗯/好的/对」）在 `SoftPaused` 内自动吞咽并恢复播报不误中断；确认 `HardCancel` 后按 `PlaybackBuffer` 真实已播报采样比例精确截断落库文本（附加中断标记），杜绝未播出口内容污染下轮上下文 |

---

## 4. ASR 流水线、`UtteranceFilter` 与短噪声回落

### 4.1 Silero VAD v5 与短噪声回落参数

| 常量 / 配置 | 数值 | 所在文件 | 职责说明 |
| :--- | :---: | :--- | :--- |
| `threshold` | `0.45` | `vad_silero.rs` | Silero VAD v5 语音激活概率阈值（512 样本 = 32ms 窗，16kHz） |
| `min_silence_duration` | `0.10 s` | `vad_silero.rs` | Silero 内部尾静音判定下限，加速静默切换 |
| `ONSET_CONFIRM_MS` | `60 ms` | `asr_pipeline/mod.rs` | 连续 3 帧（20ms×3）起音确认后才置位 `is_turn_active()`，过滤键盘敲击/瞬态杂音 |
| `MIN_SPEECH_MS` | `120 ms` | `asr_pipeline/mod.rs` | 低于 120ms 的语音片段不允许提交为正式语句 |
| `SHORT_NOISE_DISCARD_MS` | `250 ms` | `asr_pipeline/mod.rs` | 短于 `MIN_SPEECH_MS` 的脉冲噪声在静音满 250ms 后自动丢弃并复位 `in_speech = false`，触发 `VadState(speaking=false)` 让前端回落至 `listening_idle` |
| `MAX_UTTERANCE_SAMPLES_16K` | `320,000` (20s) | `asr_pipeline/mod.rs` | 单句 SenseVoiceSmall 离线精修最大缓冲时长 |
| `DEFAULT_PREROLL_MS` | `280 ms` | `audio.rs` | 零堆分配环形预滚缓冲，保留起音前 280ms 音素防止吞首字 |

### 4.2 后台流式 Paraformer 角色边界
- 默认 `AsrMode::Dual` 下，后台流式 **Paraformer**（`VOICE_STREAMING_ASR_MODEL_DIR`）随上行音频实时产出内部 `partial` 文本，**仅用于两项后端能力**：
  1. 为双信号神经判停提供实时文本语义输入；
  2. 为两阶段打断提供 `asr_token_confirmed` 提前硬打断信号。
- **不向前端推送 `transcript_partial` 草稿字幕**：避免前端字幕闪烁与精修前后跳变；所有用户字幕均以句尾 **SenseVoiceSmall** 精修后的 `transcript_final` 为准。

### 4.3 `UtteranceFilter` 滤噪规则（`asr_pipeline/filter.rs`）
在提交给 `turn_executor` 之前，SenseVoiceSmall 精修输出必须通过 `UtteranceFilter::is_valid(text, event)`，否则静默丢弃（不触发 LLM，也不消耗首轮问候快路径）：
1. **非语音声学事件拦截**：若 SenseVoice 标出非 `Speech` 事件（如 `BGM`、`Laughter`、`Applause`、`Cough`、`Sneeze`、`Noise`），直接拒绝。
2. **纯标点 / 空内容拦截**：剥离非字母数字字符后为空则拒绝。
3. **单字符噪声拦截**：
   - 单个 ASCII 字母或数字（如 `"W."`、`"a"`）直接拒绝；
   - 单个中文语气/咳嗽/叹气助词（`啊`、`呃`、`额`、`嗯`、`哦`、`唉`、`哎`、`诶`、`呵`、`哈`、`嘿`、`哼`、`唔`、`噢`、`呀`、`哇`、`咦`、`嘶`、`咳`）直接拒绝。

---

## 5. 双信号神经判停决策表（`agent-turn-detector.service`）

`voice-media` 在上行循环中集成 `DualTurnDetectorClient`（`crates/voice-media/src/turn_detector.rs`），调用本地纯 CPU ONNX 融合服务 `agent-turn-detector.service`（`127.0.0.1:18202`，`MemoryMax=1536M`），融合 **Smart Turn v3.2**（音频韵律，最多截取尾段 8 秒 / `128,000` 样本 @ 16kHz）与 **LiveKit turn-detector v0.4.1-intl**（多语言文本语义，自动透传上一轮 assistant 与多轮历史上下文并按概率分档动态映射静音上限）。

### 触发条件与决策矩阵

触发条件：`!client_asr && pipeline.in_speech() && speech_ms >= 120 && silence_ms >= 200 && !turn_check_fired`

| 场景 / 服务返回 | 判定模式 (`mode`) | `voice-media` 动作 | 静音上限 (`silence_ceiling_ms`) |
| :--- | :--- | :--- | :---: |
| 神经服务正常返回且 `complete == true` | `dual`（音频+文本融合） | **EARLY COMMIT**：立即调用 `pipeline.commit_now()` 触发 SenseVoiceSmall 精修并提交回合 | 复位 `520 ms` |
| 神经服务正常返回且 `complete == false` | `dual` | **HOLD**：判定用户仍在思考停顿，延长静音容忍窗口等待继续说话 | 延长至 `1300 ms` |
| 用户在 HOLD 期间重新开口 (`speaking == true`) | — | 清除 `turn_check_fired`，继续采集当前语句 | 复位 `520 ms` |
| 请求超时（**`160 ms`** 硬超时）或 HTTP 非 2xx / 服务未配置 | `heuristic_fallback` | 无缝回退至本地 `HeuristicSemanticTurnDetector`（按句末标点与 `silence_ms` 计算概率，阈值 **`0.72`** 判定 `complete`） | 按 `complete` 同上执行 |
| 静音达到当前 `silence_ceiling_ms`（`520 ms` 或 `1300 ms`） | 兜底提交 | `TurnAsrPipeline` 强制触发句末精修与提交，防止无限等待 | 复位 `520 ms` |
| 客户端主动发送 `{"type":"speech_end"}` | 客户端显式收口 | 立即触发 `pipeline.flush()` 提交当前句 | 复位 `520 ms` |
