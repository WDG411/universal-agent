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
        val sentPcmFrames = mutableListOf<ByteArray>()
        var commitCount = 0
        val sentTextTurns = mutableListOf<String>()
        var interruptCount = 0
        var closed = false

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
        transport.emit(VoiceTransportEvent.AssistantToken("今天晴朗微风"))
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
}
