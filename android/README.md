# Universal Agent — Android 客户端（Kotlin + Jetpack Compose）

基于 Material You（Material 3）设计语言的原生 Android 智能助手与全双工实时语音客户端。

## 核心架构

1. **视觉与交互（Material 3）**
   - `ui/theme/Theme.kt`：Android 12+ 壁纸动态取色（Dynamic Color）、多套柔和主色、浅色 / 深色 / 纯黑 OLED 模式。
   - `ui/theme/FlClashComponents.kt`：大圆角 Tonal 色阶卡片、状态胶囊、分组设置行。
   - `ui/voice/VoiceCallScreen.kt`：沉浸式实时语音通话界面，带实时振幅呼吸光球、实时计时、可展开自动滚动字幕卡、扬声器/听筒/蓝牙路由切换。

2. **原生通信音频管线（`core/audio/`）**
   - `NativeAudioEngine.kt`：`AudioManager.MODE_IN_COMMUNICATION` + 硬件级 `AcousticEchoCanceler` / `NoiseSuppressor` / `AutomaticGainControl`，16kHz 单声道采集、100ms 预滚缓冲、VAD 分段与播报期音量闪避（Ducking）。
   - `VoicePreviewPlayer.kt`：基于 `USAGE_MEDIA` 的后台 IO 音色试听播放器。
   - `VoiceCallForegroundService.kt`：`microphone | mediaPlayback` 前台保活服务，保障息屏与后台通话不断流。

3. **全双工二进制 WebSocket 语音通道（`voice/`）**
   - `WsVoiceTransport.kt`：对接 `WSS /api/voice/ws`，通话期间复用单条长连接，边说话边推送 20ms PCM 二进制帧，接收服务端首句快切原始音频二进制帧，支持同连接 `interrupt` 打断与 `401`/`403`/`4401` 令牌过期异步续期重连。
   - `VoiceCallController.kt`：通话状态机，统一协调音频引擎、WebSocket 通道与两层语义插话检测（`/api/voice/barge-in`）。

## 本地打开与构建

1. 使用 **Android Studio Ladybug (2024.2)+** 直接打开 `android/` 目录，IDE 会自动下载 Gradle 8.x 与依赖。
2. 连接 Android 8.0+（推荐 Android 12+ 以体验壁纸动态取色）真机，点击 **Run** 安装调试。
3. 首次打开填写后端 HTTPS 地址（默认 `https://agent.wdg.ccwu.cc:8444`）并登录，即可开始文字对话或点击语音按钮发起实时语音通话。
