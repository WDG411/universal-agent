package com.agentreact.android

import com.agentreact.android.core.audio.AudioRoute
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

        override fun connect(
            threadId: String,
            prefs: AppPreferences,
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
        assertEquals(CallVisualState.CONNECTING, controller.state.value.visualState)

        transport.emit(VoiceTransportEvent.SessionReady(sessionId = "sess-ready", outputSampleRate = 24_000))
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
    fun `two-stage soft barge-in transitions soft_pause to resume_playback and records QoS metrics`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val guard = FakeForegroundGuard()
        val controller = VoiceCallController(
            voiceTransport = transport,
            foregroundGuard = guard,
            prefsProvider = { AppPreferences() },
            ensureThreadId = { "thread-soft" },
            dispatcher = dispatcher,
        )

        controller.startCall("thread-soft")
        advanceUntilIdle()
        transport.emit(VoiceTransportEvent.SessionReady(sessionId = "sess-1", outputSampleRate = 24_000))
        transport.emit(VoiceTransportEvent.Transcript("讲个故事"))
        transport.emit(VoiceTransportEvent.AssistantToken("从前有座山"))
        transport.emit(VoiceTransportEvent.RemoteSpeakingChanged(true))
        advanceUntilIdle()

        assertEquals(CallVisualState.SPEAKING, controller.state.value.visualState)

        // 第一阶段：soft_pause
        transport.emit(VoiceTransportEvent.SoftPause(turnId = "turn-1", fadeOutMs = 30))
        advanceUntilIdle()

        assertTrue(controller.state.value.softPaused)
        assertEquals(CallVisualState.SOFT_PAUSED, controller.state.value.visualState)
        assertEquals(0f, transport.lastRemoteVolume, 0.001f)

        // 恢复分支：resume_playback
        transport.emit(VoiceTransportEvent.ResumePlayback(turnId = "turn-1"))
        advanceUntilIdle()

        assertFalse(controller.state.value.softPaused)
        assertNull(controller.state.value.bargeInHint)
        assertEquals(CallVisualState.SPEAKING, controller.state.value.visualState)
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
    fun `two-stage soft barge-in escalates soft_pause to hard_cancel`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val guard = FakeForegroundGuard()
        val controller = VoiceCallController(
            voiceTransport = transport,
            foregroundGuard = guard,
            prefsProvider = { AppPreferences() },
            ensureThreadId = { "thread-hard" },
            dispatcher = dispatcher,
        )

        controller.startCall("thread-hard")
        advanceUntilIdle()
        transport.emit(VoiceTransportEvent.SessionReady(sessionId = "sess-2", outputSampleRate = 24_000))
        transport.emit(VoiceTransportEvent.Transcript("介绍一下北京"))
        transport.emit(VoiceTransportEvent.AssistantToken("北京是中国的首都"))
        transport.emit(VoiceTransportEvent.RemoteSpeakingChanged(true))
        advanceUntilIdle()

        transport.emit(VoiceTransportEvent.SoftPause(turnId = "turn-2", fadeOutMs = 30))
        advanceUntilIdle()
        assertEquals(CallVisualState.SOFT_PAUSED, controller.state.value.visualState)

        // 升级分支：hard_cancel 立即中止当前轮次并恢复远端音量基线
        transport.emit(VoiceTransportEvent.HardCancel(turnId = "turn-2", reason = "sustained_user_speech"))
        advanceUntilIdle()

        assertFalse(controller.state.value.softPaused)
        assertEquals(CallVisualState.LISTENING_IDLE, controller.state.value.visualState)
        assertEquals(1.0f, transport.lastRemoteVolume, 0.001f)
        assertEquals("已打断", controller.state.value.bargeInHint)

        controller.hangUp()
    }

    @Test
    fun `9-state priority keeps CONNECTING and RECONNECTING above MUTED and clears streaming on Reconnecting`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val guard = FakeForegroundGuard()
        val controller = VoiceCallController(
            voiceTransport = transport,
            foregroundGuard = guard,
            prefsProvider = { AppPreferences() },
            ensureThreadId = { "thread-priority" },
            dispatcher = dispatcher,
        )

        controller.startCall("thread-priority")
        advanceUntilIdle()
        assertEquals(CallVisualState.CONNECTING, controller.state.value.visualState)

        // 连接中静音：CONNECTING 优先级高于 MUTED
        controller.toggleMute()
        advanceUntilIdle()
        assertTrue(controller.state.value.muted)
        assertEquals(CallVisualState.CONNECTING, controller.state.value.visualState)

        // 连接建立并收到服务端 SessionReady 后落入 MUTED
        transport.emit(VoiceTransportEvent.Connected)
        transport.emit(VoiceTransportEvent.SessionReady(sessionId = "sess-priority", outputSampleRate = 24_000))
        advanceUntilIdle()
        assertEquals(CallVisualState.MUTED, controller.state.value.visualState)

        // 取消静音后进入 THINKING，再遇 Reconnecting 时清空 isStreaming
        controller.toggleMute()
        transport.emit(VoiceTransportEvent.Transcript("重连测试"))
        advanceUntilIdle()
        assertEquals(CallVisualState.THINKING, controller.state.value.visualState)

        controller.toggleMute()
        transport.emit(VoiceTransportEvent.Reconnecting)
        advanceUntilIdle()
        assertEquals(CallVisualState.RECONNECTING, controller.state.value.visualState)

        transport.emit(VoiceTransportEvent.Reconnected)
        advanceUntilIdle()
        assertEquals(CallVisualState.MUTED, controller.state.value.visualState)

        // 取消静音后应回到 LISTENING_IDLE（而非卡在 THINKING）
        controller.toggleMute()
        advanceUntilIdle()
        assertEquals(CallVisualState.LISTENING_IDLE, controller.state.value.visualState)

        controller.hangUp()
    }

    @Test
    fun `SoftPause and ResumePlayback guards ignore out-of-order events`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val guard = FakeForegroundGuard()
        val controller = VoiceCallController(
            voiceTransport = transport,
            foregroundGuard = guard,
            prefsProvider = { AppPreferences() },
            ensureThreadId = { "thread-guards" },
            dispatcher = dispatcher,
        )

        controller.startCall("thread-guards")
        advanceUntilIdle()
        transport.emit(VoiceTransportEvent.Connected)
        transport.emit(VoiceTransportEvent.SessionReady(sessionId = "sess-guards", outputSampleRate = 24_000))
        advanceUntilIdle()
        assertEquals(CallVisualState.LISTENING_IDLE, controller.state.value.visualState)

        // AI 未活跃时收到 SoftPause：应直接忽略
        transport.emit(VoiceTransportEvent.SoftPause(turnId = "stale-1", fadeOutMs = 30))
        advanceUntilIdle()
        assertFalse(controller.state.value.softPaused)
        assertEquals(CallVisualState.LISTENING_IDLE, controller.state.value.visualState)
        assertEquals(1.0f, transport.lastRemoteVolume, 0.001f)

        // 未处于 SoftPaused 时收到乱序 ResumePlayback：不应卡死在 SPEAKING
        transport.emit(VoiceTransportEvent.ResumePlayback(turnId = "stale-1"))
        advanceUntilIdle()
        assertEquals(CallVisualState.LISTENING_IDLE, controller.state.value.visualState)

        controller.hangUp()
    }

    @Test
    fun `LocalAmplitudeChanged updates amplitude only without flipping userSpeaking or ducking`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val guard = FakeForegroundGuard()
        var nowMs = 1_000L
        val controller = VoiceCallController(
            voiceTransport = transport,
            foregroundGuard = guard,
            prefsProvider = { AppPreferences() },
            ensureThreadId = { "thread-amp" },
            dispatcher = dispatcher,
            nowMsProvider = { nowMs },
        )

        controller.startCall("thread-amp")
        advanceUntilIdle()
        transport.emit(VoiceTransportEvent.Connected)
        transport.emit(VoiceTransportEvent.SessionReady(sessionId = "sess-amp", outputSampleRate = 24_000))
        advanceUntilIdle()

        nowMs += 100L
        transport.emit(VoiceTransportEvent.LocalAmplitudeChanged(0.65f))
        advanceUntilIdle()
        assertEquals(0.65f, controller.amplitude.value, 0.001f)
        assertEquals(CallVisualState.LISTENING_IDLE, controller.state.value.visualState)

        // AI 播报时本地采集振幅变化不应触发远端 Ducking
        transport.emit(VoiceTransportEvent.RemoteSpeakingChanged(true))
        nowMs += 100L
        transport.emit(VoiceTransportEvent.LocalAmplitudeChanged(0.85f))
        advanceUntilIdle()
        assertEquals(0.85f, controller.amplitude.value, 0.001f)
        assertEquals(CallVisualState.SPEAKING, controller.state.value.visualState)
        assertEquals(1.0f, transport.lastRemoteVolume, 0.001f)

        controller.hangUp()
    }

    @Test
    fun `terminal Disconnected event terminates call, stops foreground guard, and surfaces error`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val guard = FakeForegroundGuard()
        val controller = VoiceCallController(
            voiceTransport = transport,
            foregroundGuard = guard,
            prefsProvider = { AppPreferences() },
            ensureThreadId = { "thread-disconnect" },
            dispatcher = dispatcher,
        )

        controller.startCall("thread-disconnect")
        advanceUntilIdle()
        transport.emit(VoiceTransportEvent.Connected)
        transport.emit(VoiceTransportEvent.SessionReady(sessionId = "sess-disconnect", outputSampleRate = 24_000))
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

    @Test
    fun `missing SessionReady times out with error instead of faking listening state`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeVoiceTransport()
        val guard = FakeForegroundGuard()
        val controller = VoiceCallController(
            voiceTransport = transport,
            foregroundGuard = guard,
            prefsProvider = { AppPreferences() },
            ensureThreadId = { "thread-timeout" },
            dispatcher = dispatcher,
        )

        controller.startCall("thread-timeout")
        advanceUntilIdle()
        transport.emit(VoiceTransportEvent.Connected)
        advanceUntilIdle()

        assertFalse(controller.state.value.active)
        assertEquals(CallVisualState.OFF, controller.state.value.visualState)
        assertTrue(controller.state.value.error?.contains("超时") == true)
        assertEquals(1, guard.stopCount)
        assertEquals(1, transport.closeCount)
    }
}
