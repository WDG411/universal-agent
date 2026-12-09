# Agent Voice — Android 客户端（Kotlin + Jetpack Compose）

仿 **FlClash** Material You 设计语言的原生 Android 语音对话客户端，面向 **WebRTC 全双工实时语音** 架构演进。

## 核心架构

1. **视觉与交互（Material 3 / FlClash 风格）**
   - `ui/theme/Theme.kt`：Android 12+ 壁纸动态取色（Dynamic Color）、多套柔和主色、浅色 / 深色 / 纯黑 OLED 模式。
   - `ui/theme/FlClashComponents.kt`：22dp 大圆角 Tonal 色阶卡片（弱化硬边框）、状态胶囊、分组设置行。
   - `ui/voice/VoiceCallScreen.kt`：沉浸式实时语音通话界面，带实时振幅呼吸光球、可展开/折叠弹性字幕卡、扬声器/听筒/蓝牙路由切换。

2. **原生通信音频管线（`core/audio/`）**
   - `NativeAudioEngine.kt`：`AudioManager.MODE_IN_COMMUNICATION` + 硬件级 `AcousticEchoCanceler` / `NoiseSuppressor` / `AutomaticGainControl`，16kHz 单声道采集、VAD 分段与播报期音量闪避（Ducking）。
   - `VoiceCallForegroundService.kt`：`microphone | mediaPlayback` 前台保活服务，保障息屏与后台通话不断流。

3. **传输抽象与 WebRTC 演进（`voice/`）**
   - `VoiceTransport.kt`：解耦上层通话状态机与底层传输协议。
   - 一期 `SseVoiceTransport.kt`：直接对接现有 `POST /api/voice/chat/stream` + `POST /api/voice/barge-in`（两层语义打断 + 预转写文本零二次 ASR 续接）。
   - 二期 `WebRtcVoiceTransport.kt`：预留 LiveKit Android SDK / `libwebrtc` 接入点，接入后 UI 与状态机零修改。

## 本地打开与构建

1. 使用 **Android Studio Ladybug (2024.2)+** 直接打开 `android/` 目录，IDE 会自动下载 Gradle 8.x 与依赖。
2. 连接 Android 8.0+（推荐 Android 12+ 以体验壁纸动态取色）真机，点击 **Run** 安装调试。
3. 首次打开进入底部「设置」填写后端 HTTPS 地址（默认 `https://agent.wdg.ccwu.cc`）并登录，即可在「对话」页点击悬浮按钮发起实时语音通话。
