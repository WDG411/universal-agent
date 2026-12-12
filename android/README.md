# Universal Agent — Android 客户端（Kotlin + Jetpack Compose）

基于 Material You（Material 3）设计语言的原生 Android 智能助手与全双工实时语音客户端，采用清晰的四层架构（UI / State Coordinator / Domain Repository / Core Transport & Device Seam）与纯 JVM 单元测试底座。

## 模块分层架构

```text
com.agentreact.android
├── di/
│   └── AppContainer.kt                # 统一装配 PreferencesStore、HTTP/SSE、6 个 Repository、媒体与语音工厂
├── core/
│   ├── network/
│   │   ├── AuthorizedHttpTransport.kt # 可注入 OkHttpClient/Json、IPv6 优先 DNS、单飞 401 双令牌刷新锁、SharedFlow 过期广播
│   │   ├── SseStreamClient.kt         # 统一 SSE 帧解析、多行 data 拼接、取消绑定与指数退避重连
│   │   ├── PreferencesStore.kt        # DataStore 偏好 + Android Keystore AES-GCM 令牌加密
│   │   └── models/                    # 按业务域拆分（Auth / Chat / Knowledge / ModelConsole / AdminConsole / Voice）
│   ├── media/
│   │   ├── DeviceMediaRepository.kt   # MediaStore 查询、Android 13/14 权限判定、FileProvider 拍照、16MB LruCache 缩略图
│   │   └── AttachmentMessageComposer.kt # 纯 JVM 12KB 预算截断、扩展名白名单、Markdown 附件块拼装与 formatFileSize
│   ├── audio/
│   │   ├── VadSegmenter.kt            # 纯 JVM 能量 VAD、100ms 预滚、尾静音切分与 WAV 封装
│   │   ├── NativeAudioEngine.kt       # VoiceAudioPort 实现：MODE_IN_COMMUNICATION + 硬件 AEC/NS/AGC + API 31+ 路由 + PCM/编码播报
│   │   ├── VoicePreviewPlayer.kt      # USAGE_MEDIA 音色试听播放器
│   │   └── VoiceCallForegroundService.kt # 前台保活服务与 AndroidCallForegroundGuard
│   ├── voice/
│   │   ├── LocalVoiceModelManager.kt  # 端侧 SenseVoiceSmall ASR 与 Piper ONNX 音色包流式下载、防 Zip Slip 解压与清理
│   │   ├── OnDeviceSentenceChunker.kt # 纯 JVM 流式文本断句切分器
│   │   └── SherpaOnnxSpeechProcessor.kt # 端侧 Sherpa-ONNX ASR/TTS 推理引擎与预热管理
│   └── update/
│       ├── AppUpdater.kt              # 复用 AuthorizedHttpTransport + SseStreamClient 的版本检查/下载/安装器
│       └── AppUpdateCoordinator.kt    # 单一 StateFlow<UpdateState> 自动更新协调器
├── data/repository/
│   ├── AuthRepository.kt              # 登录、Refresh Cookie 提取、POST /api/auth/logout 吊销与 PreferencesStore 落盘事务
│   ├── ChatRepository.kt              # 会话 CRUD、历史消息、12 种 ChatSseEvent 解码、HITL 恢复与合规事件流
│   ├── KnowledgeRepository.kt         # 知识库 CRUD、切块检索配置、文档上传入库编排与召回预览
│   ├── ModelConsoleRepository.kt      # 模型目录、平台/模型/默认职责管理与百炼目录导入
│   ├── AdminConsoleRepository.kt      # 数据大屏、用户、角色、接口、提示词、邮箱、公告接口
│   └── VoiceConfigRepository.kt       # 语音配置拉取与只读音色可用性校验（禁止静默回退）、试听音频、Barge-in 评估
├── voice/
│   ├── VoiceTransport.kt              # VoiceTransport / VoiceAudioPort / CallForegroundGuard / BargeInEvaluator 端口契约
│   ├── VoiceSignalingCodec.kt         # 纯 JVM 语音 JSON 信令编解码与 VoiceTurnGate turn_id 串帧门控
│   ├── WsVoiceTransport.kt            # WSS /api/voice/ws 长连接、20ms PCM 推流、首句快切二进制帧与 401/4401 续期重连
│   ├── LiveKitVoiceTransport.kt       # 基于 LiveKit Android SDK（libwebrtc）的全双工 WebRTC 音频轨与 DataChannel 信令传输
│   ├── DualVoiceTransport.kt          # LiveKit WebRTC 优先 + 超时/失败自动回退 WebSocket 的双协议传输路由器
│   └── VoiceCallController.kt         # 显式不可变 CallSessionFsm 状态机（注入四大端口，纯 JVM 可测）
└── ui/
    ├── navigation/                    # AppShell（轻量路由壳层）、AppShellViewModel、SessionCoordinator、DrawerContent
    ├── chat/                          # ChatStreamReducer（纯 JVM 归约器）、ChatViewModel、ChatWorkspaceScreen、ChatInspectorDrawer
    ├── knowledge/                     # KnowledgeViewModel（KnowledgeDialogState）、KnowledgeScreen
    ├── models/                        # ModelsViewModel（ModelsDialogState）、ModelsScreen
    ├── console/                       # ConsoleViewModel（ConsoleDialogState）、ConsoleScreen + tabs/ 7 个独立 Tab 文件
    ├── settings/                      # SettingsScreen、VoicePreviewController
    ├── voice/                         # VoiceCallScreen
    └── theme/                         # Theme、FlClashComponents、FlDataTable、FeedbackComponents
```

## `AppContainer` 依赖装配与单向数据流

- **`AppContainer`（`di/AppContainer.kt`）** 在 `AppShellViewModel` 中创建并跨配置变更保活，统一管理 `PreferencesStore`、`livePrefs` 快照、`AuthorizedHttpTransport`、`SseStreamClient`、6 个领域 Repository、`DeviceMediaRepository`、`LocalVoiceModelManager`、`AppUpdater`、`VoicePreviewPlayer` 以及 `VoiceCallController` 工厂。
- **单向状态流（UDF）**：
  - 聊天页通过 `ChatViewModel` 暴露 `StateFlow<ChatUiState>` 与 `onIntent(ChatIntent)`，流式事件全部经纯函数 `ChatStreamReducer.reduce(...)` 归约。
  - 会话过期不再使用 `AtomicReference` 回调槽，改为 `AuthorizedHttpTransport.sessionExpiredEvents: SharedFlow<Unit>` 由 `SessionCoordinator` 订阅并执行单一全量清场。
  - 知识库、模型控制台、系统控制台各自拥有独立 ViewModel 与类型互斥的 `sealed interface *DialogState`，并通过共享 `FeedbackBanners`（常规提示 2.2s 自动消失、错误保留关闭按钮）统一交互反馈。

## 核心网络与语音协议契约

1. **双令牌 401 单飞刷新（`AuthorizedHttpTransport`）**：
   - 自动附带 `Authorization: Bearer <access_token>`；优先选择 IPv6 AAAA 解析结果（`Ipv6PreferDns`）。
   - 收到 `401` 时通过单飞锁（`synchronized(refreshLock)`）检查令牌是否已被并发请求刷新；否则携带 `Cookie: agent_refresh=<refresh_token>` 调用 `POST /api/auth/refresh`，回写内存快照与 Keystore 加密存储并自动重放原请求；刷新失败则广播 `sessionExpiredEvents`。
2. **统一 SSE 协议（`SseStreamClient`）**：
   - 覆盖 `POST /api/chat/stream`、`POST /api/chat/resume`、`GET /api/chat/events`、`GET /api/app/android-release/events`。
   - 统一按空行定界 `event:` / 多行 `data:`，绑定协程取消自动 `Call.cancel()`，长连接订阅内置指数退避重连（2s → 30s）。
3. **全双工双模语音协议（`DualVoiceTransport` + `LiveKitVoiceTransport` / `WsVoiceTransport` + `VoiceCallController`）**：
   - **LiveKit WebRTC**：调用 `POST /api/voice/webrtc/session` 获取令牌并接入自托管 LiveKit SFU，音频走 libwebrtc 原生 Opus 全双工轨道，信令走可靠 DataChannel。
   - **WebSocket 通道**：端点 `WSS /api/voice/ws`（携带 `Authorization` 请求头，建连后通过上行 `session_start` JSON 传递 `thread_id`、音色、语速、知识库与模型配置）。
   - 上行：20ms 16kHz PCM 二进制帧、`session_start` / `speech_end` / `text_turn` / `interrupt` JSON 控制帧。
   - 下行：`turn_start` / `session_ready` / `ready` / `vad_state` / `transcript` / `token` / `audio_meta` + 二进制音频帧 / `audio_abort` / `done` / `error`（含 `code`，收到 `SESSION_REVOKED` 时立即触发全局会话过期清场）。
   - 播报期两层语义打断：能量门控触发后截取 WAV 经 `BargeInEvaluator`（`POST /api/voice/barge-in`）判定附和（忽略并恢复音量）或语义打断（立刻清空播放队列并发送 `interrupt`）。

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
