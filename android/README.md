# Universal Agent — Android 客户端（Kotlin + Jetpack Compose）

基于 Material You（Material 3）设计语言的原生 Android 智能助手与全双工实时语音、AI 代打电话客户端，采用清晰的四层架构（UI / State Coordinator / Domain Repository / Core Transport & Device Seam）与纯 JVM 单元测试底座，全面对齐服务端纯 Rust 网关与 LiveKit WebRTC 全双工实时语音栈。

> 服务端与语音/PSTN 全链路架构规范请参见 `agent-react` 主仓 `docs/voice/*`。

## 模块分层架构

```text
com.agentreact.android
├── di/
│   └── AppContainer.kt                # 统一装配 PreferencesStore、HTTP/SSE、7 个 Repository、通讯录、媒体与 LiveKit/PSTN 协调器
├── core/
│   ├── network/
│   │   ├── AuthorizedHttpTransport.kt # 可注入 OkHttpClient/Json、IPv6 优先 DNS、协程取消绑定、单飞 401 双令牌刷新锁、SharedFlow 过期广播
│   │   ├── SecretTransport.kt         # SEC-02 三段点分混合信封（RSA-OAEP / AES-GCM，enc:v1:<ek>.<iv>.<ct>，兼容历史 JSON）严格 Fail-Closed 解密
│   │   ├── SseStreamClient.kt         # 统一 SSE 帧解析、多行 data 拼接、流尾刷新、取消绑定与指数退避重连
│   │   ├── PreferencesStore.kt        # DataStore 偏好（含每会话挂载知识库持久化）+ Android Keystore AES-GCM 令牌加密（进程内 SecretKey 缓存）
│   │   └── models/                    # 按业务域拆分（Auth / Chat / Knowledge / ModelConsole / AdminConsole / Voice / Pstn）
│   ├── contacts/
│   │   └── DeviceContactsRepository.kt # 系统通讯录检索与号码规范化（供代打电话选号）
│   ├── media/
│   │   ├── DeviceMediaRepository.kt   # MediaStore 查询、Android 13/14 权限判定、FileProvider 拍照、16MB LruCache 缩略图
│   │   └── AttachmentMessageComposer.kt # 纯 JVM 12KB 预算截断、扩展名白名单、Markdown 附件块拼装与 formatFileSize
│   ├── audio/
│   │   ├── AudioRoute.kt              # 音频路由枚举（SPEAKER / EARPIECE / BLUETOOTH）
│   │   ├── Pcm16kRecorder.kt          # 16kHz 单声道 16-bit PCM 轻量录音器（供耳语「按住说话」转写）
│   │   ├── VoicePreviewPlayer.kt      # USAGE_MEDIA 音色试听播放器（全链路 IO 线程释放）
│   │   ├── PstnRecordingPlayerController.kt # 全局单实例 PSTN 录音播放器（本地 LRU 缓存、拖动、±5s、1.0x~2.0x 倍速与时间轴联动）
│   │   └── VoiceCallForegroundService.kt # 前台保活服务与 AndroidCallForegroundGuard
│   └── update/
│       ├── AppUpdater.kt              # 复用 AuthorizedHttpTransport + SseStreamClient 的版本检查/下载/安装器（后端已最新时不回落 GitHub 匿名 API）
│       └── AppUpdateCoordinator.kt    # 单一 StateFlow<UpdateState> 自动更新协调器
├── data/repository/
│   ├── AuthRepository.kt              # 登录、账号注册与邮箱验证码、Refresh Cookie 提取、POST /api/auth/logout 吊销与落盘事务
│   ├── ChatRepository.kt              # 会话 CRUD、历史消息、12 种 ChatSseEvent 后台 IO 解码、HITL 恢复与合规事件流
│   ├── KnowledgeRepository.kt         # 知识库 CRUD、切块检索配置、文档上传入库编排与召回预览
│   ├── ModelConsoleRepository.kt      # 模型目录、平台/模型/默认职责管理（/api/models/set-role）与百炼目录导入
│   ├── AdminConsoleRepository.kt      # 数据大屏、用户、角色、接口、提示词、邮箱、公告、本地 TTS 引擎管理接口
│   ├── VoiceConfigRepository.kt       # 语音配置拉取与只读音色可用性校验（禁止静默回退）、试听音频拉取
│   └── PstnCallRepository.kt          # 代打电话状态、分身档案、常用联系人、场景模板、外呼确认单、通话控制（takeover release_sco=false）与 /api/voice/transcribe 耳语转写接口
├── voice/
│   ├── VoiceTransport.kt              # VoiceTransport / CallForegroundGuard 端口契约与下行事件模型
│   ├── VoiceSignalingCodec.kt         # 纯 JVM DataChannel Proto3 oneof JSON 信令编解码与 VoiceTurnGate turn_id 串帧门控
│   ├── LiveKitVoiceTransport.kt         # 纯 LiveKit WebRTC（libwebrtc）全双工音轨、3A 采集、纯振幅 LocalAmplitudeProcessor 与可靠 DataChannel 信令传输
│   ├── LiveKitAudioHelpers.kt         # LiveKit 音频路由与振幅计算辅助
│   ├── AndroidCallForegroundGuard.kt  # 前台通话服务生命周期守卫
│   ├── VoiceCallController.kt         # 显式不可变 9 态 CallSessionFsm 状态机（服务端权威驱动，纯 JVM 可测）
│   ├── PstnCallCoordinator.kt         # PSTN 代打电话草稿暂存（PstnSetupDraft）、外呼确认单与通话控制协调器
│   ├── PstnAssetsController.kt        # PSTN 分身档案、常用联系人与场景模板 CRUD 控制器
│   ├── PstnBridgeStatusController.kt  # PSTN 硬件通道状态与 60s 蓝牙配对倒计时控制器
│   ├── PstnCallStateReducer.kt        # 纯函数 PSTN 通话状态归约器（含终态防串帧保护与结束原因中文化）
│   ├── PstnCallSignalingParser.kt     # PSTN DataChannel 控制帧、状态事件与 PstnSetupDraft 模型
│   └── PstnLiveKitObserver.kt         # 实时旁听与 App 内直接人工接管（默认旁听、屏蔽底层电话通道）房间传输层
└── ui/
    ├── auth/                          # LoginScreen（含注册入口与邮箱验证码流程）
    ├── navigation/                    # AppShell（顶层挂载 AppMessageHost 与 PstnCallReplaySheet）、AppShellRoutes、AppShellViewModel、SessionCoordinator、DrawerContent、PstnNavigationRoutes
    ├── chat/                          # ChatStreamReducer（纯 JVM 归约器）、ChatViewModel、ChatWorkspaceScreen、ChatWelcomeStage、ChatInspectorDrawer、PstnTranscriptClassifier、PstnTranscriptItems（归档卡内嵌迷你播放器）
    ├── knowledge/                     # KnowledgeViewModel（KnowledgeDialogState）、KnowledgeScreen（受控开关关闭时全页面隐藏）
    ├── models/                        # ModelsViewModel（ModelsDialogState）、ModelsScreen
    ├── console/                       # ConsoleViewModel（ConsoleDialogState）、ConsoleScreen + tabs/ 8 个独立 Tab 文件（含 TtsTab）
    ├── settings/                      # SettingsScreen（8 子页含 SettingsProfileSubPage [个人信息/改名/改密]、SettingsPstnSubPage、SettingsPstnDialogs [基于 FlFormSheet]、SettingsVoiceSubPage）、VoicePreviewController
    ├── voice/                         # VoiceCallScreen、PstnCallSetupSheet、PstnGatewayStatusCard、PstnContactsPickerCard、PstnCallMonitorOverlay + PstnCallMonitorComponents（现代通话页、默认旁听、无拨号盘）、PstnWhisperInputBar（悬浮胶囊耳语+按住说话）、PstnRecordingMiniPlayer、PstnCallReplaySheet、PstnAssetsCards、PstnPersonaEditorCard
    └── theme/                         # Theme、FlClashComponents、FlDialogs（FlFormSheet/FlConfirmDialog/FlTagPill）、FlDataTable、FlResizablePanel（FlResizableScrollBox/FlResizableLazyBox/FlResizableSectionCard + FlResizablePanelPolicy）、FeedbackComponents（AppMessageHost/AppFeedbackController/LocalAppFeedback）
```

## `AppContainer` 依赖装配与单向数据流

- **`AppContainer`（`di/AppContainer.kt`）** 在 `AppShellViewModel` 中创建并跨配置变更保活，统一管理 `PreferencesStore`、`livePrefs` 快照、`AuthorizedHttpTransport`、`SseStreamClient`、7 个领域 Repository、`DeviceContactsRepository`、`DeviceMediaRepository`、`AppUpdater`、`VoicePreviewPlayer`、`PstnRecordingPlayerController`、`LiveKitVoiceTransport`、`AndroidCallForegroundGuard`、`VoiceCallController` 工厂以及 `PstnCallCoordinator`。
- **单向状态流（UDF）、系统组件与重组隔离**：
  - `AppShell` 通过 `AppShellRoutes` 将各领域 `StateFlow` 下推至对应路由容器内局部收集，避免聊天流式输出或通话状态更新触发全应用顶层重组。
  - 聊天页通过 `ChatViewModel` 暴露 `StateFlow<ChatUiState>` 与独立诊断流 `diagnosticTurnsByThread` / `liveStateJsonByThread`（仅在右侧 Inspector 打开时收集）；流式事件在 `Dispatchers.IO` 解码后经纯函数 `ChatStreamReducer.reduce(...)` 归约。
  - 会话过期通过 `AuthorizedHttpTransport.sessionExpiredEvents: SharedFlow<Unit>` 由 `SessionCoordinator` 订阅并执行单一全量清场（含清空代打草稿与录音缓存）。
  - **统一全局顶部消息提示、凭据回显与系统弹窗**：`AppShell` 与各 `ModalBottomSheet`（`FlFormSheet` / `PstnCallSetupSheet` / `PstnCallReplaySheet`）顶部挂载居中自适应圆胶囊 `AppMessageHost`（浅色高光白 / 深色炭灰微描边、语义微光圆形徽章、弹簧缩放动效、上滑关闭、`hostStack` 多窗口协调、`FeedbackBanners` 自动桥接）；模型平台 API Key、用户密码与 SMTP 密码全链路经 SEC-02 解密回显（默认实心圆密码掩码 + 眼睛明文切换，未修改不误提交）；编辑表单与删除/退出确认统一收口至 `FlFormSheet`（含 `imePadding()` 与未保存修改二次确认）、`FlConfirmDialog` 与 `FlTagPill`。
  - **代打电话体验闭环**：`PstnSetupDraft` 持久暂存表单防误滑丢失（侧栏展示「代打电话 · 草稿」）；`PstnContactsPickerCard` 置顶打通软件常用通讯录（无需系统权限，选中自动切分身）并融合去重手机通讯录；对话内「通话归档」卡片与「最近代打记录」内嵌 `PstnRecordingMiniPlayer`，点击「边听边看」呼出 `PstnCallReplaySheet` 实现双端字幕高亮与点字跳音。
  - 受控开关联动：当后台 `knowledge_entry` 开关关闭时，设置页、聊天页、模型角色绑定与侧栏/附件抽屉自动隐藏知识库相关入口；当服务端未启用 PSTN 能力（`/api/pstn/status` 返回 `404`）时，代打电话入口自动静默隐藏。

## 核心网络与纯 LiveKit WebRTC 语音协议契约

1. **双令牌 401 单飞刷新（`AuthorizedHttpTransport`）**：
   - 自动附带 `Authorization: Bearer <access_token>`；优先选择 IPv6 AAAA 解析结果（`Ipv6PreferDns`）；全部挂起请求绑定协程取消自动 `Call.cancel()`。
   - 收到 `401` 时通过单飞锁（`synchronized(refreshLock)`）检查令牌是否已被并发请求刷新；否则携带 `Cookie: agent_refresh=<refresh_token>` 调用 `POST /api/auth/refresh`，回写内存快照与 Keystore 加密存储并自动重放原请求；刷新失败则广播 `sessionExpiredEvents`。
2. **统一 SSE 协议（`SseStreamClient`）**：
   - 覆盖 `POST /api/chat/stream`、`POST /api/chat/resume`、`GET /api/chat/events`、`GET /api/streams/updates`。
   - 统一按空行定界 `event:` / 多行 `data:`（并在流尾自动刷新未换行帧），绑定协程取消自动 `Call.cancel()`，长连接订阅内置指数退避重连（2s → 30s）。
3. **纯 LiveKit WebRTC + 服务端权威全双工语音协议（`LiveKitVoiceTransport` + `VoiceSignalingCodec` + `VoiceCallController`）**：
   - **纯 LiveKit WebRTC 媒体与 DataChannel 信令**：调用 `POST /api/voice/sessions` 获取房间令牌并接入自托管 LiveKit SFU；上行启用 libwebrtc 原生 3A（AEC3 / NS / AGC / HPF）与 Opus SPEECH（`dtx = false`、`red = true`）连续帧推送；控制信令采用可靠 DataChannel 的 Proto3 oneof JSON 格式（已彻底移除旧 WebSocket 的 `AudioMeta` / `AudioAbort`）。
   - **服务端双路精修 ASR（Paraformer + SenseVoiceSmall）与不推草稿字幕**：
     - 音频直走 LiveKit 上行音轨至服务端 Rust `voice-media` 引擎：由 **Silero VAD v5** 负责端点检测与打断门控，**后台流式 Paraformer + SenseVoiceSmall** 完成双路精修转写；服务端**不推草稿字幕**，前端仅展示最终精修后的用户转写，免去草稿抖动与本地模型下载负担。
     - 下行 TTS 固定由服务端指定音色（本地 GPU 多引擎 TTS 网关 3 个克隆音色 `my_voice` / `my_voice_calm` / `my_voice_bright` 或 3 个 **Edge-TTS** 系统音色：晓晓、云希、晓曼粤语）经远端音轨播报，严禁静默跨音色/跨引擎回退。
   - **9 态服务端权威状态机 + `VoiceTurnGate` + 纯振幅 `LocalAmplitudeProcessor`**：
     - `CallSessionFsm` 维护 9 个显式不可变视觉态：`OFF`、`CONNECTING`、`RECONNECTING`、`MUTED`、`LISTENING_IDLE`、`LISTENING_ACTIVE`、`THINKING`、`SPEAKING`、`SOFT_PAUSED`。
     - `LocalAmplitudeProcessor` **仅负责本地光球振幅动画**，不参与说话状态或打断判定；服务端下行的 `vad_state`（`VadState`）是 `userSpeaking` 的唯一真相源。
     - `VoiceTurnGate` 基于 `turn_start` / `turn_done` 与 `turn_id` 执行线程安全串帧门控：在打断后丢弃旧轮次残余事件，直至新一轮 `turn_start` 到来。
   - **全量 DataChannel 信令集**：
     - **上行信令（协议 9 种，客户端实际发送 8 种）**：`session_start`（通话中热更新音色/语速/知识库）、`text_turn`、`interrupt`、`speech_end`、`call_active`、`human_takeover`（固定 `release_sco = false`）、`whisper_hint`、`hangup_call`（手动 `send_dtmf` 拨号盘已移除，IVR 按键由服务端 LLM `[DTMF:X]` 自动下发）。
     - **下行信令（共 13 种）**：`session_ready`、`vad_state`、`turn_start`、`transcript_partial`、`transcript_final`、`soft_pause`、`hard_cancel`、`resume_playback`、`assistant_token`、`turn_done`（含 `ttfa_ms` / `e2e_ms`）、`error`（含 `code`，收到 `SESSION_REVOKED` 时立即触发全局会话过期清场）、`call_state`、`dtmf_sent`。

## 本地开发与单元测试

### 环境要求
- **Android Studio Ladybug (2024.2)+** 或 **JDK 17 + Android SDK (compileSdk 35)**。

### 常用命令（在 `android/` 目录执行）
```bash
# 运行全部 JVM 单元测试
./gradlew testDebugUnitTest --stacktrace

# 编译 Debug Kotlin 源码
./gradlew :app:compileDebugKotlin --stacktrace

# 构建 Release APK
./gradlew :app:assembleRelease --stacktrace
```

GitHub Actions（`.github/workflows/android-build.yml`）在 PR 阶段执行 `./gradlew testDebugUnitTest` 与 `:app:assembleDebug` 门禁；正式发版推送 Gitee `origin/android`（或直接推送 GitHub `android` 分支），由 Cloudflare Worker（`https://ci-hook.wdg.ccwu.cc/`）触发 `workflow_dispatch` 后经 `sync-from-gitee` 主动拉取同步，并执行单测与固定签名 `:app:assembleRelease` 发布至 `android-dev` Pre-release。

## Release 混淆（ProGuard / R8）规则清单

当前 `app/build.gradle.kts` 中 `release` 构建已启用 `isMinifyEnabled = true` 与 `isShrinkResources = true`，`android/app/proguard-rules.pro` 配合各依赖自带的 consumer ProGuard 规则共同覆盖以下保护项：

1. **`kotlinx.serialization` 序列化器与伴生对象**：
   - 保留 `com.agentreact.android.core.network.**$$serializer`、`com.agentreact.android.core.update.**$$serializer` 与对应 `Companion`（`kotlinx-serialization` 同时自带全量 `@Serializable` consumer 规则）。
   - 保留 `kotlinx.serialization.SerialName` 注解与泛型签名（`-keepattributes *Annotation*, InnerClasses, Signature`）。
2. **LiveKit / WebRTC**：
   - LiveKit Android SDK 已通过 consumer `proguard.txt` 内置 `io.livekit.android.**`、`livekit.org.webrtc.**` 与 JNI 保护规则。
3. **OkHttp / Okio / Kotlin Coroutines**：
   - 依赖内置 consumer ProGuard 规则；`proguard-rules.pro` 中通过 `-dontwarn okhttp3.**` 与 `-dontwarn okio.**` 抑制可选平台警告。
4. **Android 四大组件与 FileProvider**：
   - `MainActivity`、`VoiceCallForegroundService`、`FileProvider` 及 `androidx.core.content.FileProvider` 由 AGP 自动生成 keep 规则。
