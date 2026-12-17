# Universal Agent — Android 客户端仓（`android`）

本仓承载 **Universal Agent** 的原生 Android 客户端（Kotlin + Jetpack Compose + Material 3 + LiveKit WebRTC）及其 GitHub Actions CI 固定签名发版流水线。

> **架构边界说明**：本仓聚焦 Android 客户端开发与发版。全 Rust 后端网关、前端工作台、数据库字典与语音/PSTN 全链路架构（LiveKit SFU / `voice-media` / `pstn-bridge` / `agent-turn-detector` / 可插拔本地 GPU TTS 网关：默认 Qwen3-TTS，支持热切 CosyVoice3 & CosyVoice2）请统一查阅 `agent-react` 主仓 `docs/`（语音与代打电话专题见主仓 `docs/voice/*`），Dell G15 生产运维与排障请查阅 `agent-react-ops` 仓 `docs/voice-runbook.md`。

## 核心能力

- **全双工实时语音通话**：纯 LiveKit WebRTC 媒体通道 + 可靠 DataChannel Proto3 oneof JSON（13 种下行事件 + 9 种上行指令），配合服务端 **Silero VAD v5 + 后台流式 Paraformer + SenseVoiceSmall** 双路精修与双阶段柔和打断（`soft_pause` / `resume_playback` / `hard_cancel`）；客户端采用 9 态不可变 FSM + `VoiceTurnGate`，建连严格等待服务端 `session_ready`（`8s` 超时报错挂断，禁止假就绪），`LocalAmplitudeProcessor` 仅驱动光球振幅，服务端 `VadState` 为唯一 `userSpeaking` 真相源。
- **AI 代打电话（PSTN 三方房间）**：支持融合通讯录选号（置顶软件常用通讯录 + 去重手机通讯录）、多套第一人称分身档案、常用联系人（含对方信息档案）与场景模板管理（设置页「代打电话管理」）、草稿暂存（`PstnSetupDraft`）、HITL 可编辑开场白确认单、现代极简全屏通话监看页（默认开启实时旁听、无拨号盘、彻底屏蔽底层硬件细节）、纯函数终态防串帧归约器（`PstnCallStateReducer`）、文字与「按住说话」SenseVoice 转写耳语提词（`PstnWhisperInputBar` + `/api/voice/transcribe`）、App 内一键真身麦克风接管（`release_sco = false`），以及归档通话录音迷你播放器与双端字幕时间轴联动回放（`PstnRecordingMiniPlayer` / `PstnCallReplaySheet`）；新对话欢迎页与输入 `+` 托盘均提供代打电话入口，当服务端未启用 PSTN 能力（`/api/pstn/status` 返回 `404`）时自动静默隐藏。
- **统一系统反馈、可缩放滚动视口与弹窗组件**：全应用异步提示收敛至顶部居中自适应悬浮圆胶囊 `AppMessageHost`（浅色高光白 / 深色精致炭灰微描边与柔光阴影、语义微光圆形徽章、弹簧缩放动效、上滑关闭与 `hostStack` 多窗口栈防遮挡协调）；所有内嵌长列表与长文本区块（最近代打记录、通讯录选号、深度思考与工具步骤、知识库挂载、诊断事件流、模型/音色选择器、公告与引用详情等）统一采用系统级可缩放滚动视口 `FlResizablePanel`（`FlResizableScrollBox` / `FlResizableLazyBox` / `FlResizableSectionCard`），杜绝「一页到底」，支持屏高限幅、内部滚动、底部手柄上下拖拽缩放与一键展开/还原；编辑表单与破坏性确认弹窗统一使用 `FlFormSheet` 与 `FlConfirmDialog`。
- **实时流式对话与 HITL**：统一 POST-SSE 协议（`SseStreamClient`），支持弱网重连、旁路合规拦截卡片、工具调用追踪、人工决策恢复与按会话持久化的已挂载知识库（`PreferencesStore`）。
- **知识库、模型控制台与系统管理**：覆盖个人知识库管理与召回预览（当管理员关闭 `knowledge_entry` 受控开关时全页面自动隐藏知识库入口）、多租户模型平台配置及 8 标签页 RBAC 管理控制台（含本地 GPU TTS 引擎切换与启停）；模型平台 API Key、用户密码与 SMTP 密码均采用 SEC-02 三段点分混合信封（`enc:v1:<ek>.<iv>.<ct>`）本地解密回显（默认实心圆密码掩码，点眼睛图标一键切换明文，未改动不误提交）。
- **在线站点与个人账号管理**：固定直连 `https://agent.wdg.ccwu.cc`（登录页与设置页不暴露服务端地址配置），提供独立「个人信息」子页支持查看资料、修改用户名（`PATCH /api/auth/me`）与修改密码（`POST /api/auth/change-password`），内置版本检查与 `android-dev` Pre-release 自动更新。

## 目录说明

```text
.
├── android/                           # Android 客户端源码与 Gradle 工程（核心开发目录）
├── .github/workflows/android-build.yml # PR 校验门禁与 android 固定签名发版工作流
├── AGENTS.md                          # Android 客户端开发、架构约束与 CI 发版规范
└── android/README.md                  # 客户端模块分层、协议契约、本地命令与 R8 混淆清单
```

## 快速开始

### 环境要求

- **JDK 17** + **Android SDK（compileSdk 35）**（或 Android Studio Ladybug 2024.2+）

### 常用构建与校验命令

在 `android/` 目录下执行：

```bash
# 运行全部 JVM 单元测试
./gradlew testDebugUnitTest --stacktrace

# 编译 Debug Kotlin 源码
./gradlew :app:compileDebugKotlin --stacktrace

# 构建 Debug APK
./gradlew :app:assembleDebug --stacktrace

# 构建 Release APK
./gradlew :app:assembleRelease --stacktrace
```

仓库根目录亦内置统一命令行工具 `scripts/androidctl.py`，覆盖日常校验、发版与 CI 跟踪：

```bash
python3 scripts/androidctl.py status     # 查看分支、状态与最近提交
python3 scripts/androidctl.py verify     # 执行单测 + Debug 构建校验
python3 scripts/androidctl.py ship       # 预检后提 PR 合并至 android 并同步 GitHub
python3 scripts/androidctl.py ci-status  # 查询 GitHub Actions 构建状态（另支持 ci-log / ci-wait / ci-rerun）
python3 scripts/androidctl.py ota-check  # 检查线上 /api/app/android-release/latest 版本
```

## CI 与发版流水线

- **PR 门禁（`.github/workflows/android-build.yml`）**：自动运行 `./gradlew testDebugUnitTest` 与 `:app:assembleDebug`。
- **单源自动发版**：推送 Gitee `origin/android`（或直接推送 GitHub `android` 分支），Gitee Push Webhook 经 Cloudflare Worker（`https://ci-hook.wdg.ccwu.cc/`）触发 GitHub Actions `workflow_dispatch`，由 `sync-from-gitee` Job 主动拉取 Gitee 同步至 GitHub 镜像仓，随后执行固定签名 `:app:assembleRelease`（使用仓库 Secrets `ANDROID_KEYSTORE_BASE64` / `ANDROID_KEY_ALIAS` / `APP_SECRET_KEY`），自动发布至 GitHub `android-dev` Pre-release 并通过 Webhook（`DEPLOY_SECRET`）回传上线通知。

## 文档索引

- Android 客户端详细架构与协议：[android/README.md](./android/README.md)
- AI 代理工程约束与发版规范：[AGENTS.md](./AGENTS.md)
- 服务端与语音/PSTN 全链路架构：`agent-react` 主仓 `docs/voice/*`、`docs/architecture.md`、`docs/voice/protocol.md`、`docs/voice/pstn-design.md`
- Dell G15 语音栈运维手册：`agent-react-ops` 仓 `docs/voice-runbook.md`
