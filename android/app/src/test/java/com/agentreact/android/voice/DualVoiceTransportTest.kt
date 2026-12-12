package com.agentreact.android.voice

import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.VoiceTransportMode
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class DualVoiceTransportTest {

    private class StubTransport(
        private val shouldFailConnect: Boolean = false,
        private val hangConnect: Boolean = false,
        private val label: String = "WebRTC",
        private val nativeAudio: Boolean = true,
    ) : VoiceTransport {
        var connectCount = 0
        var closeCount = 0
        var commitCount = 0
        var interruptCount = 0
        var lastAudioRoute: AudioRoute? = null
        var lastRemoteAudioVolume: Float? = null
        var eventSink: ((VoiceTransportEvent) -> Unit)? = null

        override fun connect(
            threadId: String,
            prefs: AppPreferences,
            onEvent: (VoiceTransportEvent) -> Unit,
        ) {
            connectCount += 1
            eventSink = onEvent
            if (hangConnect) return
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

        override fun setAudioRoute(route: AudioRoute) {
            lastAudioRoute = route
        }

        override fun setRemoteAudioVolume(volume: Float) {
            lastRemoteAudioVolume = volume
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
    fun autoModeFallsBackToWsWhenWebRtcTimesOutBeforeConnect() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val webRtc = StubTransport(hangConnect = true, label = "WebRTC", nativeAudio = true)
        val ws = StubTransport(shouldFailConnect = false, label = "WS", nativeAudio = false)
        val dual = DualVoiceTransport(
            webRtcTransport = webRtc,
            wsTransport = ws,
            connectTimeoutMs = 5_000L,
            dispatcher = dispatcher,
        )
        val events = mutableListOf<VoiceTransportEvent>()

        dual.connect("t-timeout", AppPreferences(voiceTransportMode = VoiceTransportMode.AUTO)) { events += it }
        advanceTimeBy(4_999L)
        runCurrent()

        assertEquals(1, webRtc.connectCount)
        assertEquals(0, ws.connectCount)
        assertFalse(events.contains(VoiceTransportEvent.Connected))

        advanceTimeBy(1L)
        runCurrent()

        assertEquals(1, ws.connectCount)
        assertTrue(webRtc.closeCount >= 2)
        assertFalse(events.any { it is VoiceTransportEvent.Error })
        assertTrue(events.any { it is VoiceTransportEvent.TransportModeChanged && it.label == "WS" && !it.managesNativeAudio })
        assertTrue(events.contains(VoiceTransportEvent.Connected))
    }

    @Test
    fun delegatesAudioRouteAndRemoteVolumeToActiveTransport() {
        val webRtc = StubTransport(shouldFailConnect = false, label = "WebRTC", nativeAudio = true)
        val ws = StubTransport(shouldFailConnect = false, label = "WS", nativeAudio = false)
        val dual = DualVoiceTransport(webRtc, ws)

        dual.connect("t-audio-1", AppPreferences(voiceTransportMode = VoiceTransportMode.AUTO)) {}
        dual.setAudioRoute(AudioRoute.EARPIECE)
        dual.setRemoteAudioVolume(0.25f)

        assertEquals(AudioRoute.EARPIECE, webRtc.lastAudioRoute)
        assertEquals(0.25f, webRtc.lastRemoteAudioVolume)
        assertEquals(null, ws.lastAudioRoute)
        assertEquals(null, ws.lastRemoteAudioVolume)

        dual.connect("t-audio-2", AppPreferences(voiceTransportMode = VoiceTransportMode.WS)) {}
        dual.setAudioRoute(AudioRoute.BLUETOOTH)
        dual.setRemoteAudioVolume(0.8f)

        assertEquals(AudioRoute.BLUETOOTH, ws.lastAudioRoute)
        assertEquals(0.8f, ws.lastRemoteAudioVolume)
    }

    @Test
    fun passesThroughReconnectingReconnectedAndConnectionQualityEvents() {
        val webRtc = StubTransport(shouldFailConnect = false, label = "WebRTC", nativeAudio = true)
        val ws = StubTransport(shouldFailConnect = false, label = "WS", nativeAudio = false)
        val dual = DualVoiceTransport(webRtc, ws)
        val events = mutableListOf<VoiceTransportEvent>()

        dual.connect("t-events", AppPreferences(voiceTransportMode = VoiceTransportMode.AUTO)) { events += it }
        webRtc.eventSink?.invoke(VoiceTransportEvent.Reconnecting)
        webRtc.eventSink?.invoke(VoiceTransportEvent.ConnectionQualityChanged("poor"))
        webRtc.eventSink?.invoke(VoiceTransportEvent.Reconnected)
        webRtc.eventSink?.invoke(VoiceTransportEvent.ConnectionQualityChanged("excellent"))

        assertTrue(events.contains(VoiceTransportEvent.Reconnecting))
        assertTrue(events.contains(VoiceTransportEvent.Reconnected))
        assertTrue(events.contains(VoiceTransportEvent.ConnectionQualityChanged("poor")))
        assertTrue(events.contains(VoiceTransportEvent.ConnectionQualityChanged("excellent")))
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

    @Test
    fun lateWebRtcConnectedAfterTimeoutFallbackIsIgnored() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val webRtc = StubTransport(hangConnect = true, label = "WebRTC", nativeAudio = true)
        val ws = StubTransport(shouldFailConnect = false, label = "WS", nativeAudio = false)
        val dual = DualVoiceTransport(
            webRtcTransport = webRtc,
            wsTransport = ws,
            connectTimeoutMs = 1_000L,
            dispatcher = dispatcher,
        )
        val events = mutableListOf<VoiceTransportEvent>()

        dual.connect("t-race", AppPreferences(voiceTransportMode = VoiceTransportMode.AUTO)) { events += it }
        advanceTimeBy(1_000L)
        runCurrent()

        assertEquals(1, ws.connectCount)
        val connectedCountAfterFallback = events.count { it == VoiceTransportEvent.Connected }
        assertEquals(1, connectedCountAfterFallback)

        // 超时回退之后，旧 WebRTC 通道迟到的 Connected 不得再次触发或抢占
        webRtc.eventSink?.invoke(VoiceTransportEvent.Connected)
        assertEquals(1, events.count { it == VoiceTransportEvent.Connected })
        dual.commitSpeech()
        assertEquals(1, ws.commitCount)
        assertEquals(0, webRtc.commitCount)
    }

    @Test
    fun timeoutAfterWebRtcConnectedDoesNotFallbackToWs() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val webRtc = StubTransport(hangConnect = true, label = "WebRTC", nativeAudio = true)
        val ws = StubTransport(shouldFailConnect = false, label = "WS", nativeAudio = false)
        val dual = DualVoiceTransport(
            webRtcTransport = webRtc,
            wsTransport = ws,
            connectTimeoutMs = 1_000L,
            dispatcher = dispatcher,
        )
        val events = mutableListOf<VoiceTransportEvent>()

        dual.connect("t-connected-first", AppPreferences(voiceTransportMode = VoiceTransportMode.AUTO)) { events += it }
        advanceTimeBy(500L)
        runCurrent()
        webRtc.eventSink?.invoke(VoiceTransportEvent.Connected)

        // 即使越过原超时时间，也不应回退到 WS
        advanceTimeBy(2_000L)
        runCurrent()

        assertEquals(0, ws.connectCount)
        assertEquals(1, events.count { it == VoiceTransportEvent.Connected })
    }

    @Test
    fun autoModeRoutesToWsWhenPreferLocalTtsIsEnabled() {
        val webRtc = StubTransport(shouldFailConnect = false, label = "WebRTC", nativeAudio = true)
        val ws = StubTransport(shouldFailConnect = false, label = "WS", nativeAudio = false)
        val dual = DualVoiceTransport(webRtc, ws)
        val prefs = AppPreferences(
            voiceTransportMode = VoiceTransportMode.AUTO,
            preferLocalTts = true,
        )
        val events = mutableListOf<VoiceTransportEvent>()

        assertFalse(dual.prefersNativeAudio(prefs))
        dual.connect("t-local-tts", prefs) { events += it }

        assertEquals(0, webRtc.connectCount)
        assertEquals(1, ws.connectCount)
        assertTrue(events.any { it is VoiceTransportEvent.TransportModeChanged && it.label == "WS" && !it.managesNativeAudio })
        assertTrue(events.contains(VoiceTransportEvent.Connected))
    }

    @Test
    fun closeBeforeTimeoutPreventsOrphanWsConnection() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val webRtc = StubTransport(hangConnect = true, label = "WebRTC", nativeAudio = true)
        val ws = StubTransport(shouldFailConnect = false, label = "WS", nativeAudio = false)
        val dual = DualVoiceTransport(
            webRtcTransport = webRtc,
            wsTransport = ws,
            connectTimeoutMs = 1_000L,
            dispatcher = dispatcher,
        )
        val events = mutableListOf<VoiceTransportEvent>()

        dual.connect("t-close-race", AppPreferences(voiceTransportMode = VoiceTransportMode.AUTO)) { events += it }
        advanceTimeBy(500L)
        dual.close()
        advanceTimeBy(2_000L)
        runCurrent()

        assertEquals(0, ws.connectCount)
        assertFalse(events.contains(VoiceTransportEvent.Connected))
    }
}
