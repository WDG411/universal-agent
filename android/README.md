# Universal Agent — Android 客户端（Kotlin + Jetpack Compose）

基于 Material You（Material 3）设计语言的原生 Android 智能助手与全双工实时语音客户端，采用清晰的四层架构（UI / State Coordinator / Domain Repository / Core Transport & Device Seam）与纯 JVM 单元测试底座。

## 模块分层架构

```text
com.agentreact.android
├── di/
│   └── AppContainer.kt                # 统一装配 PreferencesStore、HTTP/SSE、6 个 Repository、媒体与语音工厂
├── core/
│   ├── network/
│   │   ├── AuthorizedHttpTransport.kt # 可注入 OkHttpClient/Json、IPv6 优先 DNS、协程取消绑定、单飞 401 双令牌刷新锁、SharedFlow 过期广播
│   │   ├── SseStreamClient.kt         # 统一 SSE 帧解析、多行 data 拼接、流尾刷新、取消绑定与指数退避重连
│   │   ├── PreferencesStore.kt        # DataStore 偏好 + Android Keystore AES-GCM 令牌加密（进程内 SecretKey 缓存）
│   │   └── models/                    # 按业务域拆分（Auth / Chat / Knowledge / ModelConsole / AdminConsole / Voice）
│   ├── media/
│   │   ├── DeviceMediaRepository.kt   # MediaStore 查询、Android 13/14 权限判定、FileProvider 拍照、16MB LruCache 缩略图
│   │   └── AttachmentMessageComposer.kt # 纯 JVM 12KB 预算截断、扩展名白名单、Markdown 附件块拼装与 formatFileSize
│   ├── audio/
│   │   ├── AudioRoute.kt              # 音频路由枚举（SPEAKER / EARPIECE / BLUETOOTH）
│   │   ├── VoicePreviewPlayer.kt      # USAGE_MEDIA 音色试听播放器（全链路 IO 线程释放）
│   │   └── VoiceCallForegroundService.kt # 前台保活服务与 AndroidCallForegroundGuard
│   ├── voice/
│   │   ├── LocalVoiceModelManager.kt  # 端侧 SenseVoiceSmall / Streaming Zipformer ASR 模型流式下载、防 Zip Slip 可取消解压与清理
│   │   ├── OnDeviceSpeechEngine.kt    # 原生 sherpa-onnx AAR 链接探测与端侧 ASR 就绪目录快照
│   │   └── SherpaOnnxSpeechProcessor.kt # 端侧 Sherpa-ONNX（OfflineRecognizer / OnlineRecognizer）推理引擎与会话生命周期管理
│   └── update/
│       ├── AppUpdater.kt              # 复用 AuthorizedHttpTransport + SseStreamClient 的版本检查/下载/安装器
│       └── AppUpdateCoordinator.kt    # 单一 StateFlow<UpdateState> 自动更新协调器
├── data/repository/
│   ├── AuthRepository.kt              # 登录、Refresh Cookie 提取、POST /api/auth/logout 吊销与 PreferencesStore 落盘事务
│   ├── ChatRepository.kt              # 会话 CRUD、历史消息、12 种 ChatSseEvent 后台 IO 解码、HITL 恢复与合规事件流
│   ├── KnowledgeRepository.kt         # 知识库 CRUD、切块检索配置、文档上传入库编排与召回预览
│   ├── ModelConsoleRepository.kt      # 模型目录、平台/模型/默认职责管理与百炼目录导入
│   ├── AdminConsoleRepository.kt      # 数据大屏、用户、角色、接口、提示词、邮箱、公告接口
│   └── VoiceConfigRepository.kt       # 语音配置拉取与只读音色可用性校验（禁止静默回退）、试听音频拉取
├── voice/
│   ├── VoiceTransport.kt              # VoiceTransport / CallForegroundGuard 端口契约与下行事件模型
│   ├── VoiceSignalingCodec.kt         # 纯 JVM 语音 JSON 信令编解码与 VoiceTurnGate turn_id 串帧门控
│   ├── VoiceAsrStrategy.kt            # 静态可插拔 ASR 策略（ServerStreaming / BaseOnDeviceAsrStrategy / Zipformer / SenseVoice）与 LocalEnergyVad
│   ├── LiveKitVoiceTransport.kt       # 纯 LiveKit WebRTC（libwebrtc）全双工音轨、LocalAudioTrack.addSink 3A 采集与 DataChannel 信令传输
│   └── VoiceCallController.kt         # 显式不可变 CallSessionFsm 状态机（IO 异步建策略，纯 JVM 可测）
└── ui/
    ├── navigation/                    # AppShell（路由级局部 StateFlow 收集）、AppShellViewModel、SessionCoordinator、DrawerContent
    ├── chat/                          # ChatStreamReducer（纯 JVM 归约器）、ChatViewModel、ChatWorkspaceScreen、ChatInspectorDrawer、MarkdownText
    ├── knowledge/                     # KnowledgeViewModel（KnowledgeDialogState）、KnowledgeScreen
    ├── models/                        # ModelsViewModel（ModelsDialogState）、ModelsScreen
    ├── console/                       # ConsoleViewModel（ConsoleDialogState）、ConsoleScreen + tabs/ 7 个独立 Tab 文件
    ├── settings/                      # SettingsScreen、VoicePreviewController
    ├── voice/                         # VoiceCallScreen
    └── theme/                         # Theme、FlClashComponents、FlDataTable、FeedbackComponents
```

## `AppContainer` 依赖装配与单向数据流

- **`AppContainer`（`di/AppContainer.kt`）** 在 `AppShellViewModel` 中创建并跨配置变更保活，统一管理 `PreferencesStore`、`livePrefs` 快照、`AuthorizedHttpTransport`、`SseStreamClient`、6 个领域 Repository、`DeviceMediaRepository`、`LocalVoiceModelManager`、`SherpaOnnxSpeechProcessor`、`AppUpdater`、`VoicePreviewPlayer` 以及 `VoiceCallController` 工厂。
- **单向状态流（UDF）与重组隔离**：
  - `AppShell` 将各领域 `StateFlow` 下推至对应路由容器内局部收集，避免聊天流式输出或通话状态更新触发全应用顶层重组。
  - 聊天页通过 `ChatViewModel` 暴露 `StateFlow<ChatUiState>` 与独立诊断流 `diagnosticTurnsByThread` / `liveStateJsonByThread`（仅在右侧 Inspector 打开时收集）；流式事件在 `Dispatchers.IO` 解码后经纯函数 `ChatStreamReducer.reduce(...)` 归约。
  - 会话过期不再使用 `AtomicReference` 回调槽，改为 `AuthorizedHttpTransport.sessionExpiredEvents: SharedFlow<Unit>` 由 `SessionCoordinator` 订阅并执行单一全量清场。
  - 知识库、模型控制台、系统控制台各自拥有独立 ViewModel 与类型互斥的 `sealed interface *DialogState`，并通过共享 `FeedbackBanners`（常规提示 2.2s 自动消失、错误保留关闭按钮）统一交互反馈。

## 核心网络与语音协议契约

1. **双令牌 401 单飞刷新（`AuthorizedHttpTransport`）**：
   - 自动附带 `Authorization: Bearer <access_token>`；优先选择 IPv6 AAAA 解析结果（`Ipv6PreferDns`）；全部挂起请求绑定协程取消自动 `Call.cancel()`。
   - 收到 `401` 时通过单飞锁（`synchronized(refreshLock)`）检查令牌是否已被并发请求刷新；否则携带 `Cookie: agent_refresh=<refresh_token>` 调用 `POST /api/auth/refresh`，回写内存快照与 Keystore 加密存储并自动重放原请求；刷新失败则广播 `sessionExpiredEvents`。
2. **统一 SSE 协议（`SseStreamClient`）**：
   - 覆盖 `POST /api/chat/stream`、`POST /api/chat/resume`、`GET /api/chat/events`、`GET /api/app/android-release/events`。
   - 统一按空行定界 `event:` / 多行 `data:`（并在流尾自动刷新未换行帧），绑定协程取消自动 `Call.cancel()`，长连接订阅内置指数退避重连（2s → 30s）。
3. **纯 LiveKit WebRTC 全双工语音协议（`LiveKitVoiceTransport` + `VoiceAsrStrategy` + `VoiceCallController`）**：
   - **纯 LiveKit WebRTC 媒体与信令**：调用 `POST /api/voice/webrtc/session` 获取令牌并接入自托管 LiveKit SFU；上行启用 libwebrtc 原生 3A（AEC3 / NS / AGC / HPF）与 Opus SPEECH（`dtx = false`、`red = true`）连续帧推送，下行 TTS 固定由服务端 GPU（GPT-SoVITS 流式）经远端音轨播报，控制信令走可靠 DataChannel。
   - **静态可插拔三模 ASR 策略（`VoiceAsrStrategy`）**：
     - **服务端双通道 Two-Pass ASR + Silero VAD**（默认）：音频直走 LiveKit 上行音轨，服务端基于 Silero VAD 实时切句，边说边下发 `transcript_partial` 实时字幕，句尾由 SenseVoiceSmall 出高精度最终转写 `transcript`。
     - **端侧流式 Zipformer / 端侧高精度 SenseVoiceSmall**：通过 `LocalAudioTrack.addSink` 直接抓取 libwebrtc 3A 净化后的 16kHz PCM，经 `BaseOnDeviceAsrStrategy` 单消费者后台串行通道执行 `LocalEnergyVad` 与 `SherpaOnnxSpeechProcessor` 推理，句尾发送 `text_turn` 上行信令。
   - **上行信令**：`session_start`（通话中热更新音色/语速/知识库）、`text_turn`、`interrupt`。
   - **下行信令**：`turn_start` / `session_ready` / `ready` / `vad_state` / `transcript_partial` / `transcript` / `token` / `audio_abort` / `done` / `error`（含 `code`，收到 `SESSION_REVOKED` 时立即触发全局会话过期清场）。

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

GitHub Actions（`.github/workflows/android-build.yml`）在 PR 阶段执行 `./gradlew testDebugUnitTest` 与 `:app:assembleDebug` 门禁，在 `android` / `main` 分支推送时执行固定签名 `:app:assembleRelease` 并发布至 `android-dev` Pre-release。

## Release 混淆（ProGuard / R8）规则清单

当前 `app/build.gradle.kts` 中 `release` 构建已启用 `isMinifyEnabled = true` 与 `isShrinkResources = true`，`android/app/proguard-rules.pro` 配合各依赖自带的 consumer ProGuard 规则共同覆盖以下保护项：

1. **`kotlinx.serialization` 序列化器与伴生对象**：
   - 保留 `com.agentreact.android.core.network.**$$serializer`、`com.agentreact.android.core.update.**$$serializer` 与对应 `Companion`（`kotlinx-serialization` 同时自带全量 `@Serializable` consumer 规则）。
   - 保留 `kotlinx.serialization.SerialName` 注解与泛型签名（`-keepattributes *Annotation*, InnerClasses, Signature`）。
2. **LiveKit / WebRTC / Sherpa-ONNX**：
   - LiveKit Android SDK 已通过 consumer `proguard.txt` 内置 `io.livekit.android.**`、`livekit.org.webrtc.**` 与 JNI 保护规则。
   - `sherpa-onnx` 通过 `-keep class com.k2fsa.sherpa.onnx.** { *; }` 保护全部 JNI 原生桥接类。
3. **OkHttp / Okio / Kotlin Coroutines**：
   - 依赖内置 consumer ProGuard 规则；`proguard-rules.pro` 中通过 `-dontwarn okhttp3.**` 与 `-dontwarn okio.**` 抑制可选平台警告。
4. **Android 四大组件与 FileProvider**：
   - `MainActivity`、`VoiceCallForegroundService` 及 `androidx.core.content.FileProvider` 由 AGP 自动生成 keep 规则。
