package com.agentreact.android

import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.audio.NativeAudioEngine
import com.agentreact.android.core.audio.PlaybackState
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.voice.CallForegroundGuard
import com.agentreact.android.voice.CallVisualState
import com.agentreact.android.voice.CaptionRole
import com.agentreact.android.voice.VoiceCallController
import com.agentreact.android.voice.VoiceTransport
import com.agentreact.android.voice.VoiceTransportEvent
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class VoiceCallControllerTest {

    private class FakeVoiceTransport : VoiceTransport {
        var onEventCallback: ((VoiceTransportEvent) -> Unit)? = null
        var mutedState = false
        var lastAudioRoute: AudioRoute? = null
        var lastRemoteVolume = 1.0f
        var interruptCount = 0
        var closeCount = 0
        val sentTextTurns = mutableListOf<String>()

        override fun connect(
            threadId: String,
            prefs: AppPreferences,
            clientAsr: Boolean,
            onCapturedAudio: ((FloatArray, Int, Float) -> Unit)?,
            onEvent: (VoiceTransportEvent) -> Unit,
        ) {
            onEventCallback = onEvent
        }

        override fun setMuted(muted: Boolean) {
            mutedState = muted
        }

        override fun setAudioRoute(route: AudioRoute) {
            lastAudioRoute = route
        }

        override fun setRemoteAudioVolume(volume: Float) {
            lastRemoteVolume = volume
        }

        override fun sendTextTurn(text: String) {
            sentTextTurns += text
        }

        override fun sendInterrupt() {
            interruptCount += 1
        }

        override fun close() {
            closeCount += 1
        }

        fun emit(event: VoiceTransportEvent) {
            onEventCallback?.invoke(event)
        }
    }

    private class FakeForegroundGuard : CallForegroundGuard {
        var startCount = 0
        var stopCount = 0
        override fun start() { startCount += 1 }
        override fun stop() { stopCount += 1 }
    }

    @Test
    fun `startCall connects, streams captions, ducks remote audio, and hangs up cleanly`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val guard = FakeForegroundGuard()
        val controller = VoiceCallController(
            voiceTransport = transport,
            foregroundGuard = guard,
            prefsProvider = { AppPreferences() },
            ensureThreadId = { "thread-1" },
            dispatcher = dispatcher,
        )

        controller.startCall("thread-1")
        advanceUntilIdle()
        assertTrue(controller.state.value.active)
        assertEquals(CallVisualState.CONNECTING, controller.state.value.visualState)
        assertEquals(1, guard.startCount)

        transport.emit(VoiceTransportEvent.Connected)
        advanceUntilIdle()
        assertEquals(CallVisualState.LISTENING_IDLE, controller.state.value.visualState)

        transport.emit(VoiceTransportEvent.PartialTranscript("帮我查"))
        transport.emit(VoiceTransportEvent.Transcript("帮我查天气"))
        transport.emit(VoiceTransportEvent.AssistantToken("今天"))
        transport.emit(VoiceTransportEvent.AssistantToken("晴朗"))
        transport.emit(VoiceTransportEvent.RemoteSpeakingChanged(true))
        advanceUntilIdle()

        assertEquals(CallVisualState.SPEAKING, controller.state.value.visualState)
        assertEquals(2, controller.state.value.captions.size)
        assertEquals(CaptionRole.USER, controller.state.value.captions[0].role)
        assertEquals("帮我查天气", controller.state.value.captions[0].text)
        assertEquals(CaptionRole.ASSISTANT, controller.state.value.captions[1].role)
        assertEquals("今天晴朗", controller.state.value.captions[1].text)

        transport.emit(VoiceTransportEvent.LocalAudioState(speaking = true, amplitude = 0.4f))
        advanceUntilIdle()
        assertEquals(0.2f, transport.lastRemoteVolume, 0.001f)

        controller.manualInterrupt()
        advanceUntilIdle()
        assertEquals(1, transport.interruptCount)
        assertEquals(1.0f, transport.lastRemoteVolume, 0.001f)

        controller.toggleMute()
        advanceUntilIdle()
        assertTrue(transport.mutedState)
        assertEquals(CallVisualState.MUTED, controller.state.value.visualState)

        controller.cycleAudioRoute(allowBluetooth = false)
        assertEquals(AudioRoute.EARPIECE, transport.lastAudioRoute)

        controller.hangUp()
        advanceUntilIdle()
        assertFalse(controller.state.value.active)
        assertEquals(CallVisualState.OFF, controller.state.value.visualState)
        assertEquals(1, guard.stopCount)
        assertEquals(1, transport.closeCount)
    }

    @Test
    fun `two-stage soft barge-in transitions soft_pause to resume_playback without clearing PCM queue`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val guard = FakeForegroundGuard()
        val engine = NativeAudioEngine()
        val controller = VoiceCallController(
            voiceTransport = transport,
            foregroundGuard = guard,
            prefsProvider = { AppPreferences() },
            ensureThreadId = { "thread-soft" },
            dispatcher = dispatcher,
            audioEngine = engine,
        )

        controller.startCall("thread-soft")
        advanceUntilIdle()
        transport.emit(VoiceTransportEvent.SessionReady(sessionId = "sess-1", outputSampleRate = 24_000))
        transport.emit(VoiceTransportEvent.Transcript("讲个故事"))
        transport.emit(VoiceTransportEvent.AssistantToken("从前有座山"))
        transport.emit(VoiceTransportEvent.RemoteSpeakingChanged(true))
        assertTrue(engine.enqueuePcm(ShortArray(960) { 12_000.toShort() }))
        advanceUntilIdle()

        val epochBefore = engine.playbackEpoch
        assertEquals(CallVisualState.SPEAKING, controller.state.value.visualState)

        // 第一阶段：soft_pause
        transport.emit(VoiceTransportEvent.SoftPause(turnId = "turn-1", fadeOutMs = 30))
        advanceUntilIdle()

        assertTrue(controller.state.value.softPaused)
        assertEquals(CallVisualState.SOFT_PAUSED, controller.state.value.visualState)
        assertEquals(PlaybackState.SOFT_PAUSED, engine.currentState())
        assertEquals(epochBefore, engine.playbackEpoch)
        assertEquals(1, engine.queuedFrameCount())
        assertEquals(0f, transport.lastRemoteVolume, 0.001f)

        // 恢复分支：resume_playback
        transport.emit(VoiceTransportEvent.ResumePlayback(turnId = "turn-1"))
        advanceUntilIdle()

        assertFalse(controller.state.value.softPaused)
        assertNull(controller.state.value.bargeInHint)
        assertEquals(CallVisualState.SPEAKING, controller.state.value.visualState)
        assertEquals(PlaybackState.PLAYING, engine.currentState())
        assertEquals(epochBefore, engine.playbackEpoch)
        assertEquals(1, engine.queuedFrameCount())
        assertEquals(1.0f, transport.lastRemoteVolume, 0.001f)

        // 正常结束并记录延迟 QoS 指标
        transport.emit(VoiceTransportEvent.TurnDone(turnId = "turn-1", ttfaMs = 310, e2eMs = 1_050))
        advanceUntilIdle()
        assertEquals(CallVisualState.LISTENING_IDLE, controller.state.value.visualState)
        assertEquals(310, controller.state.value.lastTtfaMs)
        assertEquals(1_050, controller.state.value.lastE2eMs)

        controller.hangUp()
    }

    @Test
    fun `two-stage soft barge-in escalates soft_pause to hard_cancel clearing PCM queue and incrementing epoch`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val guard = FakeForegroundGuard()
        val engine = NativeAudioEngine()
        val controller = VoiceCallController(
            voiceTransport = transport,
            foregroundGuard = guard,
            prefsProvider = { AppPreferences() },
            ensureThreadId = { "thread-hard" },
            dispatcher = dispatcher,
            audioEngine = engine,
        )

        controller.startCall("thread-hard")
        advanceUntilIdle()
        transport.emit(VoiceTransportEvent.SessionReady(sessionId = "sess-2", outputSampleRate = 24_000))
        transport.emit(VoiceTransportEvent.Transcript("介绍一下北京"))
        transport.emit(VoiceTransportEvent.AssistantToken("北京是中国的首都"))
        transport.emit(VoiceTransportEvent.RemoteSpeakingChanged(true))
        assertTrue(engine.enqueuePcm(ShortArray(960) { 9_000.toShort() }))
        advanceUntilIdle()

        val epochBefore = engine.playbackEpoch
        transport.emit(VoiceTransportEvent.SoftPause(turnId = "turn-2", fadeOutMs = 30))
        advanceUntilIdle()
        assertEquals(CallVisualState.SOFT_PAUSED, controller.state.value.visualState)
        assertEquals(1, engine.queuedFrameCount())

        // 升级分支：hard_cancel 立即清空 PCM 队列、递增 playbackEpoch 并中止当前轮次
        transport.emit(VoiceTransportEvent.HardCancel(turnId = "turn-2", reason = "sustained_user_speech"))
        advanceUntilIdle()

        assertFalse(controller.state.value.softPaused)
        assertEquals(CallVisualState.LISTENING_IDLE, controller.state.value.visualState)
        assertEquals(PlaybackState.STOPPED, engine.currentState())
        assertEquals(0, engine.queuedFrameCount())
        assertEquals(epochBefore + 1L, engine.playbackEpoch)
        assertEquals(epochBefore + 1L, controller.state.value.playbackEpoch)
        assertEquals(1.0f, transport.lastRemoteVolume, 0.001f)
        assertEquals("已打断", controller.state.value.bargeInHint)

        controller.hangUp()
    }

    @Test
    fun `terminal Disconnected event terminates call, stops foreground guard, and surfaces error`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val guard = FakeForegroundGuard()
        val engine = NativeAudioEngine()
        val controller = VoiceCallController(
            voiceTransport = transport,
            foregroundGuard = guard,
            prefsProvider = { AppPreferences() },
            ensureThreadId = { "thread-disconnect" },
            dispatcher = dispatcher,
            audioEngine = engine,
        )

        controller.startCall("thread-disconnect")
        advanceUntilIdle()
        transport.emit(VoiceTransportEvent.Connected)
        transport.emit(VoiceTransportEvent.Transcript("测试断连"))
        transport.emit(VoiceTransportEvent.RemoteSpeakingChanged(true))
        advanceUntilIdle()

        assertTrue(controller.state.value.active)
        assertEquals(CallVisualState.SPEAKING, controller.state.value.visualState)
        assertEquals(1, guard.startCount)
        assertEquals(0, guard.stopCount)

        transport.emit(VoiceTransportEvent.Disconnected("LiveKit WebRTC 连接已断开"))
        advanceUntilIdle()

        assertFalse(controller.state.value.active)
        assertEquals(CallVisualState.OFF, controller.state.value.visualState)
        assertEquals(1, guard.stopCount)
        assertEquals(1, transport.closeCount)
        assertEquals("LiveKit WebRTC 连接已断开", controller.state.value.error)
    }
}
