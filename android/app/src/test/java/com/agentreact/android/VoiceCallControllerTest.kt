package com.agentreact.android.voice

import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.VoiceBargeInResponse
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class VoiceCallControllerTest {

    private class FakeVoiceTransport : VoiceTransport {
        var connectedThreadId: String? = null
        var onEventCallback: ((VoiceTransportEvent) -> Unit)? = null
        var prefersNativeAudioResult = false
        val audioRouteHistory = mutableListOf<AudioRoute>()
        val remoteVolumeHistory = mutableListOf<Float>()
        val sentPcmFrames = mutableListOf<ByteArray>()
        var commitCount = 0
        val sentTextTurns = mutableListOf<String>()
        var interruptCount = 0
        var closed = false

        override fun prefersNativeAudio(prefs: AppPreferences): Boolean = prefersNativeAudioResult

        override fun setAudioRoute(route: AudioRoute) {
            audioRouteHistory.add(route)
        }

        override fun setRemoteAudioVolume(volume: Float) {
            remoteVolumeHistory.add(volume)
        }

        override fun connect(
            threadId: String,
            prefs: AppPreferences,
            onEvent: (VoiceTransportEvent) -> Unit,
        ) {
            connectedThreadId = threadId
            onEventCallback = onEvent
        }

        override fun sendPcmFrame(pcmBytes: ByteArray) {
            sentPcmFrames.add(pcmBytes)
        }

        override fun commitSpeech() {
            commitCount += 1
        }

        override fun sendTextTurn(text: String) {
            sentTextTurns.add(text)
        }

        override fun sendInterrupt() {
            interruptCount += 1
        }

        override fun close() {
            closed = true
        }

        fun emit(event: VoiceTransportEvent) {
            onEventCallback?.invoke(event)
        }
    }

    private class FakeVoiceAudioPort : VoiceAudioPort {
        var configuredRoute: AudioRoute? = null
        val configuredRouteHistory = mutableListOf<AudioRoute>()
        var mutedState = false
        val volumeHistory = mutableListOf<Float>()
        val pendingPcmCompletions = mutableListOf<() -> Unit>()
        val pendingEncodedCompletions = mutableListOf<() -> Unit>()
        var stopPlaybackCount = 0
        var released = false

        var onAmplitudeCallback: ((Float) -> Unit)? = null
        var onSpeakingChangedCallback: ((Boolean) -> Unit)? = null
        var onPcmFrameCallback: ((ByteArray) -> Unit)? = null
        var onUtteranceCapturedCallback: ((ByteArray, Float, Float) -> Unit)? = null

        override fun configureCommunicationAudio(route: AudioRoute) {
            configuredRoute = route
            configuredRouteHistory.add(route)
        }

        override fun setMuted(isMuted: Boolean) {
            mutedState = isMuted
        }

        override fun setPlaybackVolume(volume: Float) {
            volumeHistory.add(volume)
        }

        override fun startCapture(
            scope: CoroutineScope,
            onAmplitude: (Float) -> Unit,
            onSpeakingChanged: (Boolean) -> Unit,
            onPcmFrame: ((ByteArray) -> Unit)?,
            onError: ((String) -> Unit)?,
            onUtteranceCaptured: (wavBytes: ByteArray, durationSec: Float, rms: Float) -> Unit,
        ) {
            onAmplitudeCallback = onAmplitude
            onSpeakingChangedCallback = onSpeakingChanged
            onPcmFrameCallback = onPcmFrame
            onUtteranceCapturedCallback = onUtteranceCaptured
        }

        override fun writePcmChunk(bytes: ByteArray, sampleRate: Int, onWritten: () -> Unit) {
            pendingPcmCompletions.add(onWritten)
        }

        override fun playEncodedChunk(bytes: ByteArray, mediaType: String, onFinished: () -> Unit) {
            pendingEncodedCompletions.add(onFinished)
        }

        override fun stopPlayback() {
            stopPlaybackCount += 1
            pendingPcmCompletions.clear()
            pendingEncodedCompletions.clear()
        }

        override fun stopCapture() = Unit

        override fun release() {
            released = true
        }
    }

    private class FakeForegroundGuard : CallForegroundGuard {
        var started = false
        var stopped = false
        override fun start() {
            started = true
        }
        override fun stop() {
            stopped = true
        }
    }

    @Test
    fun `full duplex flow transitions from connecting to speaking and back to listening`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val audioPort = FakeVoiceAudioPort()
        val guard = FakeForegroundGuard()
        val controller = VoiceCallController(
            voiceTransport = transport,
            audioPort = audioPort,
            foregroundGuard = guard,
            bargeInEvaluator = BargeInEvaluator { _, _, _ -> VoiceBargeInResponse("ignore", "") },
            prefsProvider = { AppPreferences(accessToken = "tok") },
            ensureThreadId = { "thread-auto" },
            dispatcher = dispatcher,
        )

        controller.startCall("thread-1")
        assertTrue(guard.started)
        assertEquals(CallVisualState.CONNECTING, controller.state.value.visualState)

        transport.emit(VoiceTransportEvent.Connected)
        assertEquals(CallVisualState.LISTENING_IDLE, controller.state.value.visualState)

        // 空闲期 PCM 帧正常推流
        audioPort.onPcmFrameCallback?.invoke(byteArrayOf(1, 2, 3, 4))
        assertEquals(1, transport.sentPcmFrames.size)

        // 用户说完触发 commitSpeech -> THINKING
        audioPort.onUtteranceCapturedCallback?.invoke(byteArrayOf(0), 1.0f, 0.05f)
        assertEquals(1, transport.commitCount)
        assertEquals(CallVisualState.THINKING, controller.state.value.visualState)

        // 下行文字与 PCM 音频块 -> SPEAKING
        transport.emit(VoiceTransportEvent.Transcript("今天天气怎么样"))
        transport.emit(VoiceTransportEvent.AssistantToken("今天晴朗"))
        val firstAssistantId = controller.state.value.captions.last().id
        transport.emit(VoiceTransportEvent.AssistantToken("微风"))
        assertEquals(firstAssistantId, controller.state.value.captions.last().id)
        transport.emit(VoiceTransportEvent.AudioChunk(1, "audio/pcm;rate=24000", byteArrayOf(5, 6)))
        assertEquals(CallVisualState.SPEAKING, controller.state.value.visualState)
        assertEquals(2, controller.state.value.captions.size)

        // 播报完成 + Done -> 回到 LISTENING_IDLE
        audioPort.pendingPcmCompletions.removeAt(0).invoke()
        transport.emit(VoiceTransportEvent.Done)
        assertEquals(CallVisualState.LISTENING_IDLE, controller.state.value.visualState)

        controller.hangUp()
        assertTrue(guard.stopped)
        assertTrue(transport.closed)
        assertTrue(audioPort.released)
        assertFalse(controller.state.value.active)
    }

    @Test
    fun `amplitude flow is independent and throttled by 50ms and 0_02 delta`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val audioPort = FakeVoiceAudioPort()
        var nowMs = 1_000L
        val controller = VoiceCallController(
            voiceTransport = transport,
            audioPort = audioPort,
            foregroundGuard = FakeForegroundGuard(),
            bargeInEvaluator = BargeInEvaluator { _, _, _ -> VoiceBargeInResponse("ignore", "") },
            prefsProvider = { AppPreferences(accessToken = "tok") },
            ensureThreadId = { "t-amp" },
            dispatcher = dispatcher,
            nowMsProvider = { nowMs },
        )

        controller.startCall("t-amp")
        val stateBefore = controller.state.value
        assertEquals(0f, controller.amplitude.value, 0.0001f)

        // 变化小于 0.02 阈值被忽略
        audioPort.onAmplitudeCallback?.invoke(0.01f)
        assertEquals(0f, controller.amplitude.value, 0.0001f)

        // 首次超过阈值立即发射
        audioPort.onAmplitudeCallback?.invoke(0.25f)
        assertEquals(0.25f, controller.amplitude.value, 0.0001f)

        // 50ms 窗口内即使大幅变化也被节流
        nowMs += 30L
        audioPort.onAmplitudeCallback?.invoke(0.80f)
        assertEquals(0.25f, controller.amplitude.value, 0.0001f)

        // 超过 50ms 但变化小于 0.02 仍不发射
        nowMs += 30L
        audioPort.onAmplitudeCallback?.invoke(0.26f)
        assertEquals(0.25f, controller.amplitude.value, 0.0001f)

        // 超过 50ms 且变化 >= 0.02 正常更新，且不触发 VoiceCallUiState 重建
        audioPort.onAmplitudeCallback?.invoke(0.60f)
        assertEquals(0.60f, controller.amplitude.value, 0.0001f)
        assertTrue(controller.state.value === stateBefore)

        // 静音立即清零振幅
        controller.toggleMute()
        assertEquals(0f, controller.amplitude.value, 0.0001f)

        controller.hangUp()
        assertEquals(0f, controller.amplitude.value, 0.0001f)
    }

    @Test
    fun `backchannel during playback is ignored without interrupting assistant`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val audioPort = FakeVoiceAudioPort()
        val controller = VoiceCallController(
            voiceTransport = transport,
            audioPort = audioPort,
            foregroundGuard = FakeForegroundGuard(),
            bargeInEvaluator = BargeInEvaluator { _, _, _ ->
                VoiceBargeInResponse(action = "ignore", text = "嗯嗯好的")
            },
            prefsProvider = { AppPreferences(accessToken = "tok", selectedAsrId = "asr-1") },
            ensureThreadId = { "t-1" },
            dispatcher = dispatcher,
        )

        controller.startCall("t-1")
        transport.emit(VoiceTransportEvent.Connected)
        transport.emit(VoiceTransportEvent.AudioChunk(1, "audio/pcm;rate=24000", byteArrayOf(1, 2)))
        assertEquals(CallVisualState.SPEAKING, controller.state.value.visualState)

        // 播报期间用户发出短暂附和（满足能量/时长门控进入语义评估）
        audioPort.onSpeakingChangedCallback?.invoke(true)
        assertEquals(0.35f, audioPort.volumeHistory.last())

        audioPort.onUtteranceCapturedCallback?.invoke(byteArrayOf(9, 9), 0.8f, 0.04f)
        assertEquals(0, transport.interruptCount)
        assertEquals(0, audioPort.stopPlaybackCount)
        assertEquals(1.0f, audioPort.volumeHistory.last())
        assertEquals("已忽略附和「嗯嗯好的」", controller.state.value.bargeInHint)
        assertEquals(CallVisualState.SPEAKING, controller.state.value.visualState)

        controller.hangUp()
    }

    @Test
    fun `semantic barge-in stops playback sends interrupt and submits new text turn`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val audioPort = FakeVoiceAudioPort()
        val controller = VoiceCallController(
            voiceTransport = transport,
            audioPort = audioPort,
            foregroundGuard = FakeForegroundGuard(),
            bargeInEvaluator = BargeInEvaluator { _, _, _ ->
                VoiceBargeInResponse(action = "interrupt", text = "等等，改查上海天气")
            },
            prefsProvider = { AppPreferences(accessToken = "tok", selectedAsrId = "asr-1") },
            ensureThreadId = { "t-2" },
            dispatcher = dispatcher,
        )

        controller.startCall("t-2")
        transport.emit(VoiceTransportEvent.Connected)
        transport.emit(VoiceTransportEvent.AudioChunk(1, "audio/pcm;rate=24000", byteArrayOf(1, 2)))

        audioPort.onUtteranceCapturedCallback?.invoke(byteArrayOf(7, 8), 1.1f, 0.06f)

        assertEquals(1, transport.interruptCount)
        assertEquals(1, audioPort.stopPlaybackCount)
        assertEquals(listOf("等等，改查上海天气"), transport.sentTextTurns)
        assertEquals(CallVisualState.THINKING, controller.state.value.visualState)

        controller.hangUp()
    }

    @Test
    fun `audio abort clears pending encoded queue and stops playback`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val audioPort = FakeVoiceAudioPort()
        val controller = VoiceCallController(
            voiceTransport = transport,
            audioPort = audioPort,
            foregroundGuard = FakeForegroundGuard(),
            bargeInEvaluator = BargeInEvaluator { _, _, _ -> VoiceBargeInResponse("ignore", "") },
            prefsProvider = { AppPreferences(accessToken = "tok") },
            ensureThreadId = { "t-3" },
            dispatcher = dispatcher,
        )

        controller.startCall("t-3")
        transport.emit(VoiceTransportEvent.Connected)
        transport.emit(VoiceTransportEvent.AudioChunk(1, "audio/mpeg", byteArrayOf(1)))
        transport.emit(VoiceTransportEvent.AudioChunk(2, "audio/mpeg", byteArrayOf(2)))
        assertEquals(CallVisualState.SPEAKING, controller.state.value.visualState)

        transport.emit(VoiceTransportEvent.AudioAbort)
        assertEquals(1, audioPort.stopPlaybackCount)
        assertEquals(0, audioPort.pendingEncodedCompletions.size)
        assertEquals(CallVisualState.LISTENING_IDLE, controller.state.value.visualState)

        controller.hangUp()
    }

    @Test
    fun `reconnecting transitions visual state preserving active call and captions then restores on reconnected`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val audioPort = FakeVoiceAudioPort()
        val controller = VoiceCallController(
            voiceTransport = transport,
            audioPort = audioPort,
            foregroundGuard = FakeForegroundGuard(),
            bargeInEvaluator = BargeInEvaluator { _, _, _ -> VoiceBargeInResponse("ignore", "") },
            prefsProvider = { AppPreferences(accessToken = "tok") },
            ensureThreadId = { "t-reconn" },
            dispatcher = dispatcher,
        )

        controller.startCall("t-reconn")
        transport.emit(VoiceTransportEvent.Connected)
        transport.emit(VoiceTransportEvent.Transcript("你好"))
        transport.emit(VoiceTransportEvent.AssistantToken("你好呀"))
        transport.emit(VoiceTransportEvent.Done)
        assertEquals(CallVisualState.LISTENING_IDLE, controller.state.value.visualState)
        assertEquals(2, controller.state.value.captions.size)

        // 重连中：保持 active=true 与字幕不丢失，振幅归零且停止 PCM 上行
        audioPort.onAmplitudeCallback?.invoke(0.5f)
        transport.emit(VoiceTransportEvent.Reconnecting)
        assertTrue(controller.state.value.active)
        assertEquals(CallVisualState.RECONNECTING, controller.state.value.visualState)
        assertEquals(2, controller.state.value.captions.size)
        assertEquals(0f, controller.amplitude.value, 0.0001f)
        audioPort.onPcmFrameCallback?.invoke(byteArrayOf(1, 2, 3))
        assertEquals(0, transport.sentPcmFrames.size)

        // 重连成功：清除临时错误并恢复聆听状态
        transport.emit(VoiceTransportEvent.Error("网络波动"))
        transport.emit(VoiceTransportEvent.Reconnected)
        assertEquals(CallVisualState.LISTENING_IDLE, controller.state.value.visualState)
        assertEquals(null, controller.state.value.error)
        assertEquals(2, controller.state.value.captions.size)

        controller.hangUp()
    }

    @Test
    fun `connection quality change propagates to ui state`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val audioPort = FakeVoiceAudioPort()
        val controller = VoiceCallController(
            voiceTransport = transport,
            audioPort = audioPort,
            foregroundGuard = FakeForegroundGuard(),
            bargeInEvaluator = BargeInEvaluator { _, _, _ -> VoiceBargeInResponse("ignore", "") },
            prefsProvider = { AppPreferences(accessToken = "tok") },
            ensureThreadId = { "t-quality" },
            dispatcher = dispatcher,
        )

        controller.startCall("t-quality")
        transport.emit(VoiceTransportEvent.Connected)
        transport.emit(VoiceTransportEvent.ConnectionQualityChanged("poor"))
        assertEquals("poor", controller.state.value.connectionQuality)

        transport.emit(VoiceTransportEvent.ConnectionQualityChanged("good"))
        assertEquals("good", controller.state.value.connectionQuality)

        controller.hangUp()
    }

    @Test
    fun `webrtc mode delegates audio route to transport without calling local audioPort`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport().apply { prefersNativeAudioResult = true }
        val audioPort = FakeVoiceAudioPort()
        val controller = VoiceCallController(
            voiceTransport = transport,
            audioPort = audioPort,
            foregroundGuard = FakeForegroundGuard(),
            bargeInEvaluator = BargeInEvaluator { _, _, _ -> VoiceBargeInResponse("ignore", "") },
            prefsProvider = { AppPreferences(accessToken = "tok") },
            ensureThreadId = { "t-route" },
            dispatcher = dispatcher,
        )

        controller.startCall("t-route")
        assertEquals(listOf(AudioRoute.SPEAKER), transport.audioRouteHistory)
        assertTrue(audioPort.configuredRouteHistory.isEmpty())

        transport.emit(VoiceTransportEvent.TransportModeChanged("LiveKit", managesNativeAudio = true))
        assertEquals(AudioRoute.SPEAKER, transport.audioRouteHistory.last())
        assertTrue(audioPort.configuredRouteHistory.isEmpty())

        controller.cycleAudioRoute()
        assertEquals(AudioRoute.EARPIECE, controller.state.value.audioRoute)
        assertEquals(AudioRoute.EARPIECE, transport.audioRouteHistory.last())
        assertTrue(audioPort.configuredRouteHistory.isEmpty())

        // 回退至 WebSocket 时由本地 audioPort 接管音频路由
        transport.emit(VoiceTransportEvent.TransportModeChanged("WebSocket", managesNativeAudio = false))
        assertEquals(AudioRoute.EARPIECE, audioPort.configuredRoute)

        controller.hangUp()
    }

    @Test
    fun `webrtc instant local ducking lowers remote volume during ai active and restores on done or interrupt`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport().apply { prefersNativeAudioResult = true }
        val audioPort = FakeVoiceAudioPort()
        val controller = VoiceCallController(
            voiceTransport = transport,
            audioPort = audioPort,
            foregroundGuard = FakeForegroundGuard(),
            bargeInEvaluator = BargeInEvaluator { _, _, _ -> VoiceBargeInResponse("ignore", "") },
            prefsProvider = { AppPreferences(accessToken = "tok") },
            ensureThreadId = { "t-duck" },
            dispatcher = dispatcher,
        )

        controller.startCall("t-duck")
        transport.emit(VoiceTransportEvent.Connected)
        transport.emit(VoiceTransportEvent.TransportModeChanged("LiveKit", managesNativeAudio = true))
        transport.emit(VoiceTransportEvent.RemoteSpeakingChanged(true))
        assertEquals(CallVisualState.SPEAKING, controller.state.value.visualState)

        // AI 播报期间用户说话 -> 瞬时压低远端音量至 0.2f
        transport.emit(VoiceTransportEvent.LocalAudioState(speaking = true, amplitude = 0.5f))
        assertEquals(0.2f, transport.remoteVolumeHistory.last(), 0.0001f)

        // 用户停顿 -> 恢复至 1.0f
        transport.emit(VoiceTransportEvent.LocalAudioState(speaking = false, amplitude = 0.05f))
        assertEquals(1.0f, transport.remoteVolumeHistory.last(), 0.0001f)

        // Done 恢复音量
        transport.emit(VoiceTransportEvent.LocalAudioState(speaking = true, amplitude = 0.6f))
        assertEquals(0.2f, transport.remoteVolumeHistory.last(), 0.0001f)
        transport.emit(VoiceTransportEvent.Done)
        assertEquals(1.0f, transport.remoteVolumeHistory.last(), 0.0001f)

        // 手动打断恢复音量
        transport.emit(VoiceTransportEvent.RemoteSpeakingChanged(true))
        transport.emit(VoiceTransportEvent.LocalAudioState(speaking = true, amplitude = 0.6f))
        assertEquals(0.2f, transport.remoteVolumeHistory.last(), 0.0001f)
        controller.manualInterrupt()
        assertEquals(1.0f, transport.remoteVolumeHistory.last(), 0.0001f)

        // 静音恢复音量
        transport.emit(VoiceTransportEvent.RemoteSpeakingChanged(true))
        transport.emit(VoiceTransportEvent.LocalAudioState(speaking = true, amplitude = 0.6f))
        assertEquals(0.2f, transport.remoteVolumeHistory.last(), 0.0001f)
        controller.toggleMute()
        assertEquals(1.0f, transport.remoteVolumeHistory.last(), 0.0001f)

        controller.hangUp()
    }

    @Test
    fun `webrtc restores remote volume when remote speaking ends or reconnecting happens while ducked`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport().apply { prefersNativeAudioResult = true }
        val audioPort = FakeVoiceAudioPort()
        val controller = VoiceCallController(
            voiceTransport = transport,
            audioPort = audioPort,
            foregroundGuard = FakeForegroundGuard(),
            bargeInEvaluator = BargeInEvaluator { _, _, _ -> VoiceBargeInResponse("ignore", "") },
            prefsProvider = { AppPreferences(accessToken = "tok") },
            ensureThreadId = { "t-duck-restore" },
            dispatcher = dispatcher,
        )

        controller.startCall("t-duck-restore")
        transport.emit(VoiceTransportEvent.Connected)
        transport.emit(VoiceTransportEvent.TransportModeChanged("WebRTC", managesNativeAudio = true))

        // 远端说话期间被本地闪避至 0.2f，随后远端说话直接结束（无额外 Done）也应恢复 1.0f
        transport.emit(VoiceTransportEvent.RemoteSpeakingChanged(true))
        transport.emit(VoiceTransportEvent.LocalAudioState(speaking = true, amplitude = 0.5f))
        assertEquals(0.2f, transport.remoteVolumeHistory.last(), 0.0001f)

        transport.emit(VoiceTransportEvent.RemoteSpeakingChanged(false))
        assertEquals(1.0f, transport.remoteVolumeHistory.last(), 0.0001f)
        assertEquals(CallVisualState.LISTENING_ACTIVE, controller.state.value.visualState)

        // 闪避期间进入重连，也应立即恢复远端音量并清理远端说话态
        transport.emit(VoiceTransportEvent.RemoteSpeakingChanged(true))
        transport.emit(VoiceTransportEvent.LocalAudioState(speaking = true, amplitude = 0.5f))
        assertEquals(0.2f, transport.remoteVolumeHistory.last(), 0.0001f)

        transport.emit(VoiceTransportEvent.Reconnecting)
        assertEquals(1.0f, transport.remoteVolumeHistory.last(), 0.0001f)
        assertEquals(CallVisualState.RECONNECTING, controller.state.value.visualState)

        controller.hangUp()
    }

    @Test
    fun `ensureThreadId failure runs full hangUp cleanup and preserves error message`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val audioPort = FakeVoiceAudioPort()
        val guard = FakeForegroundGuard()
        val controller = VoiceCallController(
            voiceTransport = transport,
            audioPort = audioPort,
            foregroundGuard = guard,
            bargeInEvaluator = BargeInEvaluator { _, _, _ -> VoiceBargeInResponse("ignore", "") },
            prefsProvider = { AppPreferences(accessToken = "tok") },
            ensureThreadId = { throw IllegalStateException("创建线程超时") },
            dispatcher = dispatcher,
        )

        controller.startCall(null)

        assertTrue(guard.stopped)
        assertTrue(transport.closed)
        assertTrue(audioPort.released)
        assertFalse(controller.state.value.active)
        assertEquals(CallVisualState.OFF, controller.state.value.visualState)
        assertEquals("创建线程超时", controller.state.value.error)
    }

    @Test
    fun `cycleAudioRoute skips bluetooth when bluetooth permission is not granted`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val audioPort = FakeVoiceAudioPort()
        val controller = VoiceCallController(
            voiceTransport = transport,
            audioPort = audioPort,
            foregroundGuard = FakeForegroundGuard(),
            bargeInEvaluator = BargeInEvaluator { _, _, _ -> VoiceBargeInResponse("ignore", "") },
            prefsProvider = { AppPreferences(accessToken = "tok") },
            ensureThreadId = { "t-bt" },
            dispatcher = dispatcher,
        )

        controller.startCall("t-bt")
        controller.cycleAudioRoute(allowBluetooth = true)
        assertEquals(AudioRoute.EARPIECE, controller.state.value.audioRoute)

        controller.cycleAudioRoute(allowBluetooth = false)
        assertEquals(AudioRoute.SPEAKER, controller.state.value.audioRoute)
        assertEquals(AudioRoute.SPEAKER, audioPort.configuredRoute)

        controller.hangUp()
    }


    @Test
    fun `stale onWritten callback from aborted turn does not underflow new turn pendingPcmChunks`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val audioPort = FakeVoiceAudioPort()
        val controller = VoiceCallController(
            voiceTransport = transport,
            audioPort = audioPort,
            foregroundGuard = FakeForegroundGuard(),
            bargeInEvaluator = BargeInEvaluator { _, _, _ -> VoiceBargeInResponse("ignore", "") },
            prefsProvider = { AppPreferences(accessToken = "tok") },
            ensureThreadId = { "thread-epoch" },
            dispatcher = dispatcher,
        )

        controller.startCall("thread-epoch")
        transport.emit(VoiceTransportEvent.Connected)

        // 第一轮入队 PCM 块，保留滞后回调引用
        transport.emit(VoiceTransportEvent.AudioChunk(1, "audio/pcm;rate=24000", byteArrayOf(1, 2)))
        assertEquals(CallVisualState.SPEAKING, controller.state.value.visualState)
        val staleOnWritten = audioPort.pendingPcmCompletions.single()

        // 触发打断，递增 playbackEpoch
        controller.manualInterrupt()
        assertEquals(CallVisualState.LISTENING_IDLE, controller.state.value.visualState)

        // 新轮次入队 1 帧 PCM 块进入 SPEAKING
        transport.emit(VoiceTransportEvent.AudioChunk(2, "audio/pcm;rate=24000", byteArrayOf(3, 4)))
        assertEquals(CallVisualState.SPEAKING, controller.state.value.visualState)

        // 旧轮次滞后的 onWritten 回调到达：应被 epoch 忽略，不可把新轮次状态提前置回 LISTENING_IDLE
        staleOnWritten.invoke()
        assertEquals(CallVisualState.SPEAKING, controller.state.value.visualState)

        // 新轮次自身 onWritten 回调到达后才恢复 LISTENING_IDLE
        audioPort.pendingPcmCompletions.removeAt(0).invoke()
        assertEquals(CallVisualState.LISTENING_IDLE, controller.state.value.visualState)

        controller.hangUp()
    }
}
