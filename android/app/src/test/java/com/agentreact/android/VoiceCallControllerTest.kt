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

        override fun sendPcmFrame(pcmBytes: ByteArray) {}
        override fun commitSpeech() {}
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
}
