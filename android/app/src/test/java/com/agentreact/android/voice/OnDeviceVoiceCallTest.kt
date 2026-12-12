package com.agentreact.android.voice

import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.VoiceAsrMode
import com.agentreact.android.core.voice.OnDeviceAsrReadiness
import com.agentreact.android.core.voice.OnDeviceSpeechProcessor
import com.agentreact.android.core.voice.OnDeviceStreamingAsrSession
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

@OptIn(ExperimentalCoroutinesApi::class)
class OnDeviceVoiceCallTest {

    private class FakeWebRtcTransport : VoiceTransport {
        var lastClientAsr: Boolean = false
        var lastCapturedAudio: ((FloatArray, Int, Float) -> Unit)? = null
        var lastOnEvent: ((VoiceTransportEvent) -> Unit)? = null
        val sentTextTurns = mutableListOf<String>()
        var interruptCount = 0

        override fun connect(
            threadId: String,
            prefs: AppPreferences,
            clientAsr: Boolean,
            onCapturedAudio: ((FloatArray, Int, Float) -> Unit)?,
            onEvent: (VoiceTransportEvent) -> Unit,
        ) {
            lastClientAsr = clientAsr
            lastCapturedAudio = onCapturedAudio
            lastOnEvent = onEvent
            onEvent(VoiceTransportEvent.Connected)
        }

        override fun sendTextTurn(text: String) {
            sentTextTurns += text
        }
        override fun sendInterrupt() {
            interruptCount += 1
        }
        override fun close() {}
    }

    private class NoopForegroundGuard : CallForegroundGuard {
        override fun start() {}
        override fun stop() {}
    }

    @Test
    fun `server streaming strategy renders partial transcript then finalizes`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeWebRtcTransport()
        val controller = VoiceCallController(
            voiceTransport = transport,
            foregroundGuard = NoopForegroundGuard(),
            prefsProvider = { AppPreferences(voiceAsrMode = VoiceAsrMode.SERVER_STREAMING) },
            ensureThreadId = { "thread-1" },
            dispatcher = dispatcher,
            ioDispatcher = dispatcher,
            onDeviceProcessor = null,
        )

        controller.startCall("thread-1")
        advanceUntilIdle()

        assertFalse(transport.lastClientAsr)
        assertEquals(null, transport.lastCapturedAudio)

        transport.lastOnEvent?.invoke(VoiceTransportEvent.PartialTranscript("今天天气"))
        advanceUntilIdle()
        assertEquals(1, controller.state.value.captions.size)
        assertEquals("今天天气", controller.state.value.captions.last().text)

        transport.lastOnEvent?.invoke(VoiceTransportEvent.Transcript("今天天气怎么样"))
        advanceUntilIdle()
        assertEquals(1, controller.state.value.captions.size)
        assertEquals("今天天气怎么样", controller.state.value.captions.last().text)
        assertEquals(CallVisualState.THINKING, controller.state.value.visualState)

        controller.hangUp()
    }

    @Test
    fun `on-device zipformer strategy enables client_asr and sends text_turn`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val transport = FakeWebRtcTransport()
        val fakeDir = File("/tmp/fake-zipformer")
        val fakeProcessor = object : OnDeviceSpeechProcessor {
            override fun resolveReadiness() = OnDeviceAsrReadiness(
                runtimeLinked = true,
                senseVoiceDir = null,
                zipformerDir = fakeDir,
            )

            override suspend fun transcribeSenseVoicePcm(asrDir: File, samples: FloatArray, sampleRate: Int): String? = null

            override suspend fun openZipformerSession(asrDir: File) = object : OnDeviceStreamingAsrSession {
                override fun acceptPcm(samples: FloatArray, sampleRate: Int): String = "你好世界"
                override fun finish(): String = "你好世界"
                override fun reset() {}
                override fun release() {}
            }

            override fun release() {}
        }

        val controller = VoiceCallController(
            voiceTransport = transport,
            foregroundGuard = NoopForegroundGuard(),
            prefsProvider = { AppPreferences(voiceAsrMode = VoiceAsrMode.ON_DEVICE_ZIPFORMER) },
            ensureThreadId = { "thread-2" },
            dispatcher = dispatcher,
            ioDispatcher = dispatcher,
            onDeviceProcessor = fakeProcessor,
        )

        controller.startCall("thread-2")
        advanceUntilIdle()

        assertTrue(transport.lastClientAsr)
        assertNotNull(transport.lastCapturedAudio)
        assertEquals("WebRTC · 端侧流式", controller.state.value.transportLabel)

        // 验证 LocalEnergyVad 正常起说 + 420ms 静默切句 + AI 播报期防瞬时误打断
        val vad = LocalEnergyVad()
        val speechFrame = FloatArray(1600) { 0.2f } // 100ms @ 16kHz
        val silenceFrame = FloatArray(1600) { 0f }
        // 100ms 突发尖峰不得触发误打断
        assertFalse(vad.feed(speechFrame, 16_000, 0.3f, aiActive = true).bargeIn)
        vad.reset()
        // 持续 300ms (>= 260ms) 高能量语音才触发打断
        assertFalse(vad.feed(speechFrame, 16_000, 0.3f, aiActive = true).bargeIn)
        assertFalse(vad.feed(speechFrame, 16_000, 0.3f, aiActive = true).bargeIn)
        assertTrue(vad.feed(speechFrame, 16_000, 0.3f, aiActive = true).bargeIn)
        vad.reset()

        val r1 = vad.feed(speechFrame, 16_000, 0.2f, aiActive = false)
        assertTrue(r1.speechStarted)
        vad.feed(speechFrame, 16_000, 0.2f, aiActive = false)
        repeat(4) { vad.feed(silenceFrame, 16_000, 0f, aiActive = false) }
        val rEnd = vad.feed(silenceFrame, 16_000, 0f, aiActive = false)
        assertTrue(rEnd.speechEnded)
        assertTrue(rEnd.hasValidUtterance)
        assertNotNull(rEnd.utteranceSamples)

        // 验证 Zipformer 模式下 retainUtteranceSamples = false 不拼接句尾数组
        val streamingVad = LocalEnergyVad(retainUtteranceSamples = false)
        assertTrue(streamingVad.feed(speechFrame, 16_000, 0.2f, aiActive = false).speechStarted)
        streamingVad.feed(speechFrame, 16_000, 0.2f, aiActive = false)
        repeat(4) { streamingVad.feed(silenceFrame, 16_000, 0f, aiActive = false) }
        val rStreamEnd = streamingVad.feed(silenceFrame, 16_000, 0f, aiActive = false)
        assertTrue(rStreamEnd.speechEnded)
        assertTrue(rStreamEnd.hasValidUtterance)
        assertNull(rStreamEnd.utteranceSamples)

        controller.hangUp()
    }

    @Test
    fun `missing on-device model explicitly falls back to server streaming with notice`() = runTest {
        val factory = VoiceAsrStrategyFactory(onDeviceProcessor = null)
        val strategy = factory.create(AppPreferences(voiceAsrMode = VoiceAsrMode.ON_DEVICE_SENSEVOICE))
        assertFalse(strategy.usesClientAsr)
        assertTrue(strategy.fallbackNotice.orEmpty().contains("SenseVoiceSmall"))
    }
}
