# AGENTS.md — `agent-react-android`（Android 客户端仓）

本文件用于指导 AI 编码代理在 `agent-react-android` 仓库（`android` 分支）中开展 Android 客户端开发、单测校验与 CI 发版协作。

> **跨仓职责边界**：本仓仅维护 `android/` 客户端代码、`.github/workflows/android-build.yml` 及对应文档。全 Rust 后端网关、Web 前端、数据库架构与实时语音/PSTN 服务端全链路设计统一归档于 `agent-react` 主仓（专题规范见主仓 `docs/voice/*`）；Dell G15 运维编排与语音排障归档于 `agent-react-ops` 仓（见 `docs/voice-runbook.md`）。

## 1. 仓库焦点与分层约束

核心代码全部位于 `android/app/src/main/java/com/agentreact/android/`：

```text
android/app/src/main/java/com/agentreact/android/
├── di/             # AppContainer：统一装配存储、网络、7 个领域 Repository、通讯录、媒体与 LiveKit/PSTN 协调器
├── core/           # network（AuthorizedHttpTransport/SseStreamClient/PreferencesStore）、contacts、media、audio（Pcm16kRecorder/VoicePreviewPlayer/PstnRecordingPlayerController）、update
├── data/repository/ # 7 个领域 Repository（Auth / Chat / Knowledge / ModelConsole / AdminConsole / VoiceConfig / PstnCall）
├── voice/          # VoiceTransport、VoiceSignalingCodec、LiveKitVoiceTransport、VoiceCallController、PstnCallCoordinator（+ PstnAssetsController / PstnBridgeStatusController）、PstnCallStateReducer、PstnLiveKitObserver
└── ui/             # Jetpack Compose + Material 3 页面、ViewModel 与主题系统组件（AppMessageHost / FlDialogs / FlDataTable / FlResizablePanel）
```

### 架构与语音红线

1. **单向依赖**：`ui -> (data/repository, voice) -> core`；`di/AppContainer.kt` 作为唯一手写装配点。
2. **纯 LiveKit WebRTC + DataChannel Proto3 oneof JSON**：
   - 仅支持 LiveKit WebRTC 音轨与可靠 DataChannel 信令（完整覆盖 13 种下行事件：`session_ready`、`vad_state`、`turn_start`、`transcript_partial`、`transcript_final`、`soft_pause`、`hard_cancel`、`resume_playback`、`assistant_token`、`turn_done`、`error`、`call_state`、`dtmf_sent`，以及 9 种上行控制指令）。
   - **禁止回引入**已删除的旧 WebSocket 语音帧（`AudioMeta` / `AudioAbort`）、端侧 Sherpa-ONNX 推理（`core/voice/*`、`VoiceAsrStrategy.kt`、`ServerAsrMode`、`clientAsr`）或 `NativeAudioEngine`。
3. **服务端权威状态机与代打电话硬件透明原则**：
   - `CallSessionFsm` 保持 9 态不可变模型（`OFF` / `CONNECTING` / `RECONNECTING` / `MUTED` / `LISTENING_IDLE` / `LISTENING_ACTIVE` / `THINKING` / `SPEAKING` / `SOFT_PAUSED`），配合 `VoiceTurnGate` 以 `turn_start` / `turn_done` 串帧门控；建连后严格等待服务端 `SessionReady`（`8s` 超时报错挂断，禁止假就绪）。
   - `LocalAmplitudeProcessor` 仅负责光球振幅显示；`userSpeaking` 的唯一真相源必须是服务端 `VadState`。
   - 服务端双路精修（Silero VAD v5 + 后台流式 Paraformer + SenseVoiceSmall）不推草稿字幕；下行 TTS 严禁静默跨音色/跨引擎回退。
   - PSTN 代打电话监看端（`PstnLiveKitObserver` + `PstnCallMonitorOverlay` + `PstnCallMonitorComponents` + `PstnWhisperInputBar`）对普通用户彻底屏蔽底层蓝牙/VoLTE 硬件细节：默认开启实时旁听（左下角圆形音量键一键静音），取消拨号盘，点击「我来接管」统一发送 `release_sco = false` 并开启当前手机 App 麦克风实时对讲；耳语输入栏内置 `Pcm16kRecorder` 按住说话经 `POST /api/voice/transcribe` 复用服务端 SenseVoiceSmall 转写；通过 `PstnCallStateReducer` 丢弃终态后的延迟残余帧；服务端对 `/api/pstn/status` 返回 `404` 时静默降级隐藏入口；填写表单通过 `PstnSetupDraft` 持久暂存防误滑丢失，通讯录优先融合软件常用通讯录与系统通讯录（`PstnContactsPickerCard`），归档卡片与最近通话内嵌 `PstnRecordingMiniPlayer` 并支持 `PstnCallReplaySheet` 录音+字幕时间轴联动点字跳音。
   - **检查更新与账号体系**：`AppUpdater` 开启 `isLenient` / `coerceInputValues`，后端返回有效版本且已最新时直接返回 `UpToDate`，绝不回落 GitHub 匿名接口触发限流 403；全仓固定直连 `DEFAULT_SERVER_URL`，登录页与设置页不暴露服务端地址配置；设置页提供独立「个人信息」子页（`SettingsProfileSubPage`，接入 `GET/PATCH /api/auth/me` 与 `POST /api/auth/change-password`）。
   - **统一系统反馈、可缩放滚动容器、凭据回显与持久化**：全部异步成功/报错提示通过 `LocalAppFeedback` → 全局顶部居中圆胶囊 `AppMessageHost`（`statusBarsPadding()` 避让状态栏、语义微光圆形图标徽章、弹簧缩放滑入、向上轻滑关闭与 `hostStack` 多窗口防遮挡栈协调，覆盖 `AppFeedbackControllerTest` 单测）呈现，零内联横幅挤压；**禁止“一页到底”的无边界长区块展开**——凡嵌入表单/抽屉/弹窗/消息内的长列表或长文本（最近代打记录、选号通讯录、深度思考与工具步骤、知识库挂载、诊断事件组、模型/音色选择器、公告与引用原文等）统一复用系统组件 `FlResizablePanel`（`FlResizableScrollBox` / `FlResizableLazyBox` / `FlResizableSectionCard`，覆盖 `FlResizablePanelTest` 单测），强制按屏高动态限幅并支持内部滚动、底部手柄上下拖拽缩放与一键展开/还原；`SecretTransport` 与 Rust 网关/Web 前端统一使用三段点分 `enc:v1:<b64_ek>.<b64_iv>.<b64_ct>`（兼容旧 JSON 信封），模型平台 API Key、用户密码与发信邮箱密码均解密回显（默认实心圆掩码 + 眼睛切换，脏值判定防误覆写）；每会话挂载的知识库列表持久化于 `PreferencesStore`；复杂编辑表单优先使用 `FlFormSheet`，破坏性删除/退出确认统一使用 `FlConfirmDialog`。
4. **纯 JVM 可测性**：信令编解码（`VoiceSignalingCodec` / `PstnCallSignalingParser`）、状态机（`VoiceCallController` / `PstnCallStateReducer`）、聊天归约器（`ChatStreamReducer`）、附件编排等核心逻辑保持无 Android 框架强依赖，确保 `./gradlew testDebugUnitTest` 快速稳定运行。
5. **敏感信息保护**：严禁在代码、日志或文档中写入真实服务器用户名、明文密码、签名口令或 Token（统一使用 `$HOME` 与环境变量 / CI Secrets 名称）。

## 2. 本地校验与云端优先构建

在 `android/` 目录下执行（建议将重型 Release 打包交给 GitHub Actions CI，本地按需执行单测与 Kotlin 编译校验；也可直接使用仓库内置统一 CLI `python3 scripts/androidctl.py {status,test,verify,ship,ci-status,ci-log,ci-wait,ci-rerun,ota-check}`）：

```bash
./gradlew testDebugUnitTest --stacktrace
./gradlew :app:compileDebugKotlin --stacktrace
```

## 3. GitHub Actions CI 与发版规范

- **工作流文件**：`.github/workflows/android-build.yml`
- **PR 门禁**：触发 `./gradlew testDebugUnitTest` 与 `:app:assembleDebug`，全部通过后方可合入。
- **正式发版（单源反推为拉）**：推送至 Gitee `origin/android`（或直接推送 GitHub `android` 分支）；Gitee Push Webhook 经 Cloudflare Worker（`https://ci-hook.wdg.ccwu.cc/`）触发 GitHub Actions `workflow_dispatch`，先由 `sync-from-gitee` Job 主动从 Gitee 拉取并同步 GitHub 分支，再执行 `./gradlew testDebugUnitTest` 与固定签名 `:app:assembleRelease`（消费 CI Secrets：`ANDROID_KEYSTORE_BASE64`、`ANDROID_KEY_ALIAS`、`APP_SECRET_KEY`、`DEPLOY_SECRET`），产物发布至 `android-dev` Pre-release 并回调服务端 Webhook 同步版本信息。
- **混淆规则**：修改网络模型或序列化类时同步核查 `android/app/proguard-rules.pro`（已移除 `sherpa-onnx` 规则，保留 `kotlinx.serialization` 与 OkHttp/Okio 规则）。

## 4. 协作与交付原则

- 优先使用内置文件工具修改代码与文档，避免在 Shell 中拼接复杂内联脚本。
- 提交信息清晰聚焦变更域；保持单次 PR 聚焦、校验全绿后再合并。
- 详细客户端模块与协议说明见 [android/README.md](./android/README.md)。
