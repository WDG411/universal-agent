package com.agentreact.android.voice

import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.VoiceTransportMode
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DualVoiceTransportTest {

    private class StubTransport(
        private val shouldFailConnect: Boolean = false,
        private val label: String = "WebRTC",
        private val nativeAudio: Boolean = true,
    ) : VoiceTransport {
        var connectCount = 0
        var closeCount = 0
        var commitCount = 0
        var interruptCount = 0

        override fun connect(
            threadId: String,
            prefs: AppPreferences,
            onEvent: (VoiceTransportEvent) -> Unit,
        ) {
            connectCount += 1
            if (shouldFailConnect) {
                onEvent(VoiceTransportEvent.Error("LiveKit unavailable"))
                onEvent(VoiceTransportEvent.Done)
            } else {
                if (nativeAudio) {
                    onEvent(VoiceTransportEvent.TransportModeChanged(label = label, managesNativeAudio = true))
                }
                onEvent(VoiceTransportEvent.Connected)
            }
        }

        override fun sendPcmFrame(pcmBytes: ByteArray) = Unit

        override fun commitSpeech() {
            commitCount += 1
        }

        override fun sendTextTurn(text: String) = Unit

        override fun sendInterrupt() {
            interruptCount += 1
        }

        override fun close() {
            closeCount += 1
        }
    }

    @Test
    fun autoModeUsesWebRtcWhenAvailable() {
        val webRtc = StubTransport(shouldFailConnect = false, label = "WebRTC", nativeAudio = true)
        val ws = StubTransport(shouldFailConnect = false, label = "WS", nativeAudio = false)
        val dual = DualVoiceTransport(webRtc, ws)
        val events = mutableListOf<VoiceTransportEvent>()

        dual.connect("t-1", AppPreferences(voiceTransportMode = VoiceTransportMode.AUTO)) { events += it }
        dual.commitSpeech()

        assertEquals(1, webRtc.connectCount)
        assertEquals(0, ws.connectCount)
        assertEquals(1, webRtc.commitCount)
        assertTrue(events.any { it is VoiceTransportEvent.TransportModeChanged && it.label == "WebRTC" && it.managesNativeAudio })
        assertTrue(events.contains(VoiceTransportEvent.Connected))
    }

    @Test
    fun autoModeFallsBackToWsWhenWebRtcFailsBeforeConnect() {
        val webRtc = StubTransport(shouldFailConnect = true, label = "WebRTC", nativeAudio = true)
        val ws = StubTransport(shouldFailConnect = false, label = "WS", nativeAudio = false)
        val dual = DualVoiceTransport(webRtc, ws)
        val events = mutableListOf<VoiceTransportEvent>()

        dual.connect("t-2", AppPreferences(voiceTransportMode = VoiceTransportMode.AUTO)) { events += it }
        dual.commitSpeech()
        dual.sendInterrupt()

        assertEquals(1, webRtc.connectCount)
        assertEquals(1, ws.connectCount)
        assertEquals(1, ws.commitCount)
        assertEquals(1, ws.interruptCount)
        assertFalse(events.any { it is VoiceTransportEvent.Error })
        assertTrue(events.any { it is VoiceTransportEvent.TransportModeChanged && it.label == "WS" && !it.managesNativeAudio })
        assertTrue(events.contains(VoiceTransportEvent.Connected))
    }

    @Test
    fun wsModeConnectsWsDirectlyWithoutTouchingWebRtc() {
        val webRtc = StubTransport(shouldFailConnect = false)
        val ws = StubTransport(shouldFailConnect = false, label = "WS", nativeAudio = false)
        val dual = DualVoiceTransport(webRtc, ws)
        val events = mutableListOf<VoiceTransportEvent>()

        dual.connect("t-3", AppPreferences(voiceTransportMode = VoiceTransportMode.WS)) { events += it }

        assertEquals(0, webRtc.connectCount)
        assertEquals(1, ws.connectCount)
        assertFalse(dual.prefersNativeAudio(AppPreferences(voiceTransportMode = VoiceTransportMode.WS)))
        assertTrue(events.contains(VoiceTransportEvent.Connected))
    }

    @Test
    fun webRtcOnlyModePropagatesErrorWithoutFallback() {
        val webRtc = StubTransport(shouldFailConnect = true)
        val ws = StubTransport(shouldFailConnect = false, label = "WS", nativeAudio = false)
        val dual = DualVoiceTransport(webRtc, ws)
        val events = mutableListOf<VoiceTransportEvent>()

        dual.connect("t-4", AppPreferences(voiceTransportMode = VoiceTransportMode.WEBRTC)) { events += it }

        assertEquals(1, webRtc.connectCount)
        assertEquals(0, ws.connectCount)
        assertTrue(events.any { it is VoiceTransportEvent.Error })
    }
}
