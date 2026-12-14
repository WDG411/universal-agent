# AGENTS.md — `agent-react-android`（Android 客户端 `android` 分支）

本文件用于指导 AI 编码代理在 `agent-react-android` 仓库（`android` 分支）中开展 Android 客户端开发、单测校验与 CI 发版协作。

> **跨仓职责边界**：本分支仅维护 `android/` 客户端代码、`.github/workflows/android-build.yml` 及对应文档。全 Rust 后端网关、Web 前端、数据库架构与实时语音服务端全链路设计统一归档于 `agent-react` 主仓（语音全链路规范见主仓 `docs/voice/*`）；Dell G15 运维编排与语音排障归档于 `agent-react-ops` 仓（见 `docs/voice-runbook.md`）。

## 1. 仓库焦点与分层约束

核心代码全部位于 `android/app/src/main/java/com/agentreact/android/`：

```text
android/app/src/main/java/com/agentreact/android/
├── di/             # AppContainer：统一装配存储、网络、Repository、媒体与 LiveKit 语音工厂
├── core/           # network（AuthorizedHttpTransport/SseStreamClient/PreferencesStore）、media、audio、update
├── data/repository/ # 6 个领域 Repository（Auth / Chat / Knowledge / ModelConsole / AdminConsole / VoiceConfig）
├── voice/          # VoiceTransport、VoiceSignalingCodec、LiveKitVoiceTransport、VoiceCallController
└── ui/             # Jetpack Compose + Material 3 页面、ViewModel 与主题组件
```

### 架构与语音红线

1. **单向依赖**：`ui -> (data/repository, voice) -> core`；`di/AppContainer.kt` 作为唯一手写装配点。
2. **纯 LiveKit WebRTC + DataChannel Proto3 oneof JSON**：
   - 仅支持 LiveKit WebRTC 音轨与可靠 DataChannel 信令（完整覆盖 11 种下行事件：`session_ready`、`vad_state`、`turn_start`、`transcript_partial`、`transcript_final`、`soft_pause`、`hard_cancel`、`resume_playback`、`assistant_token`、`turn_done`、`error`）。
   - **禁止回引入**已删除的旧 WebSocket 语音帧（`AudioMeta` / `AudioAbort`）、端侧 Sherpa-ONNX 推理（`core/voice/*`、`VoiceAsrStrategy.kt`、`ServerAsrMode`、`clientAsr`）或 `NativeAudioEngine`。
3. **服务端权威状态机**：
   - `CallSessionFsm` 保持 9 态不可变模型（`OFF` / `CONNECTING` / `RECONNECTING` / `MUTED` / `LISTENING_IDLE` / `LISTENING_ACTIVE` / `THINKING` / `SPEAKING` / `SOFT_PAUSED`），配合 `VoiceTurnGate` 以 `turn_start` / `turn_done` 串帧门控。
   - `LocalAmplitudeProcessor` 仅负责光球振幅显示；`userSpeaking` 的唯一真相源必须是服务端 `VadState`。
   - 服务端双路精修（Silero VAD v5 + 后台流式 Paraformer + SenseVoiceSmall）不推草稿字幕；下行 TTS 严禁静默跨音色/跨引擎回退。
4. **纯 JVM 可测性**：信令编解码（`VoiceSignalingCodec`）、状态机（`VoiceCallController`）、聊天归约器（`ChatStreamReducer`）、附件编排等核心逻辑保持无 Android 框架强依赖，确保 `./gradlew testDebugUnitTest` 快速稳定运行。
5. **敏感信息保护**：严禁在代码、日志或文档中写入真实服务器用户名、明文密码、签名口令或 Token（统一使用 `$HOME` 与环境变量 / CI Secrets 名称）。

## 2. 本地校验与云端优先构建

在 `android/` 目录下执行（建议将重型 Release 打包交给 GitHub Actions CI，本地按需执行单测与 Kotlin 编译校验）：

```bash
./gradlew testDebugUnitTest --stacktrace
./gradlew :app:compileDebugKotlin --stacktrace
```

## 3. GitHub Actions CI 与发版规范

- **工作流文件**：`.github/workflows/android-build.yml`
- **PR 门禁**：触发 `./gradlew testDebugUnitTest` 与 `:app:assembleDebug`，全部通过后方可合入。
- **正式发版（单源反推为拉）**：只需推送至 Gitee `origin/android`（不再依赖国内直连推 `github/android`）；Gitee Push Webhook 经 Cloudflare Worker（`https://ci-hook.wdg.ccwu.cc/`）触发 GitHub Actions `workflow_dispatch`，先由 `sync-from-gitee` Job 主动从 Gitee 拉取并同步 GitHub `android` 分支，再执行 `./gradlew testDebugUnitTest` 与固定签名 `:app:assembleRelease`（消费 CI Secrets：`ANDROID_KEYSTORE_BASE64`、`ANDROID_KEY_ALIAS`、`APP_SECRET_KEY`、`DEPLOY_SECRET`），产物发布至 `android-dev` Pre-release 并回调服务端 Webhook 同步版本信息。
- **混淆规则**：修改网络模型或序列化类时同步核查 `android/app/proguard-rules.pro`（已移除 `sherpa-onnx` 规则，保留 `kotlinx.serialization` 与 OkHttp/Okio 规则）。

## 4. 协作与交付原则

- 优先使用内置文件工具修改代码与文档，避免在 Shell 中拼接复杂内联脚本。
- 提交信息清晰聚焦变更域；保持单次 PR 聚焦、校验全绿后再合并。
- 详细客户端模块与协议说明见 [android/README.md](./android/README.md)。
