package com.agentreact.android.voice

import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.VoiceBargeInResponse
import com.agentreact.android.core.voice.OnDeviceSpeechProcessor
import com.agentreact.android.core.voice.OnDeviceVoiceReadiness
import com.agentreact.android.core.voice.SynthesizedPcmAudio
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

@OptIn(ExperimentalCoroutinesApi::class)
class OnDeviceVoiceCallTest {

    @Test
    fun `on-device ASR sends text turn without uploading PCM and on-device TTS plays clauses`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        val sentPcm = mutableListOf<ByteArray>()
        val sentTexts = mutableListOf<String>()
        val writtenPcm = mutableListOf<Pair<ByteArray, Int>>()
        val synthesizedClauses = mutableListOf<String>()
        var transportCallback: ((VoiceTransportEvent) -> Unit)? = null
        var pcmCallback: ((ByteArray) -> Unit)? = null
        var utteranceCallback: ((ByteArray, Float, Float) -> Unit)? = null

        val fakeTransport = object : VoiceTransport {
            override fun connect(threadId: String, prefs: AppPreferences, onEvent: (VoiceTransportEvent) -> Unit) {
                transportCallback = onEvent
                onEvent(VoiceTransportEvent.Connected)
            }
            override fun sendPcmFrame(pcmBytes: ByteArray) { sentPcm += pcmBytes }
            override fun commitSpeech() {}
            override fun sendTextTurn(text: String) { sentTexts += text }
            override fun sendInterrupt() {}
            override fun close() {}
        }

        val fakeAudio = object : VoiceAudioPort {
            override fun configureCommunicationAudio(route: AudioRoute) {}
            override fun setMuted(isMuted: Boolean) {}
            override fun setPlaybackVolume(volume: Float) {}
            override fun startCapture(
                scope: CoroutineScope,
                onAmplitude: (Float) -> Unit,
                onSpeakingChanged: (Boolean) -> Unit,
                onPcmFrame: ((ByteArray) -> Unit)?,
                onError: ((String) -> Unit)?,
                onUtteranceCaptured: (ByteArray, Float, Float) -> Unit,
            ) {
                pcmCallback = onPcmFrame
                utteranceCallback = onUtteranceCaptured
            }
            override fun writePcmChunk(bytes: ByteArray, sampleRate: Int, onWritten: () -> Unit) {
                writtenPcm += bytes to sampleRate
                onWritten()
            }
            override fun playEncodedChunk(bytes: ByteArray, mediaType: String, onFinished: () -> Unit) { onFinished() }
            override fun stopPlayback() {}
            override fun stopCapture() {}
            override fun release() {}
        }

        val fakeProcessor = object : OnDeviceSpeechProcessor {
            override fun resolveReadiness(prefs: AppPreferences) = OnDeviceVoiceReadiness(
                useLocalAsr = true,
                useLocalTts = true,
                asrDir = File("/tmp/fake_asr"),
                ttsDir = File("/tmp/fake_tts"),
            )
            override suspend fun transcribeWav(asrDir: File, wavBytes: ByteArray): String = "端侧识别你好"
            override suspend fun synthesizeClause(ttsDir: File, text: String, speed: Float): SynthesizedPcmAudio {
                synthesizedClauses += text
                return SynthesizedPcmAudio(byteArrayOf(1, 2, 3, 4), 22050)
            }
            override fun release() {}
        }

        val controller = VoiceCallController(
            voiceTransport = fakeTransport,
            audioPort = fakeAudio,
            foregroundGuard = object : CallForegroundGuard {
                override fun start() {}
                override fun stop() {}
            },
            bargeInEvaluator = BargeInEvaluator { _, _, _ -> VoiceBargeInResponse("ignore", "") },
            prefsProvider = { AppPreferences(preferLocalAsr = true, preferLocalTts = true) },
            ensureThreadId = { "thread-1" },
            dispatcher = dispatcher,
            onDeviceProcessor = fakeProcessor,
        )

        controller.startCall("thread-1")
        pcmCallback?.invoke(byteArrayOf(0, 1, 2, 3))
        assertTrue("端侧 ASR 开启时不应上传原始 PCM 帧", sentPcm.isEmpty())

        utteranceCallback?.invoke(ByteArray(64), 1.0f, 0.1f)
        assertEquals(listOf("端侧识别你好"), sentTexts)

        transportCallback?.invoke(VoiceTransportEvent.AssistantToken("你好朋友，"))
        transportCallback?.invoke(VoiceTransportEvent.AssistantToken("端侧合成已生效。"))
        transportCallback?.invoke(VoiceTransportEvent.Done)

        assertTrue("端侧 TTS 应至少合成 1 句", synthesizedClauses.isNotEmpty())
        assertTrue("端侧 TTS 合成的 PCM 应写入本地播放通道", writtenPcm.isNotEmpty())
        assertEquals(22050, writtenPcm.first().second)

        controller.hangUp()
    }

    @Test
    fun `native audio transport skips SenseVoiceSmall prewarm and local TTS worker`() = runTest {
        val dispatcher = UnconfinedTestDispatcher(testScheduler)
        var prewarmCount = 0
        val writtenPcm = mutableListOf<Pair<ByteArray, Int>>()

        val fakeWebRtcTransport = object : VoiceTransport {
            override fun prefersNativeAudio(prefs: AppPreferences): Boolean = true
            override fun connect(threadId: String, prefs: AppPreferences, onEvent: (VoiceTransportEvent) -> Unit) {
                onEvent(VoiceTransportEvent.TransportModeChanged("WebRTC", managesNativeAudio = true))
                onEvent(VoiceTransportEvent.Connected)
            }
            override fun sendPcmFrame(pcmBytes: ByteArray) {}
            override fun commitSpeech() {}
            override fun sendTextTurn(text: String) {}
            override fun sendInterrupt() {}
            override fun close() {}
        }

        val fakeAudio = object : VoiceAudioPort {
            override fun configureCommunicationAudio(route: AudioRoute) {}
            override fun setMuted(isMuted: Boolean) {}
            override fun setPlaybackVolume(volume: Float) {}
            override fun startCapture(
                scope: CoroutineScope,
                onAmplitude: (Float) -> Unit,
                onSpeakingChanged: (Boolean) -> Unit,
                onPcmFrame: ((ByteArray) -> Unit)?,
                onError: ((String) -> Unit)?,
                onUtteranceCaptured: (ByteArray, Float, Float) -> Unit,
            ) {}
            override fun writePcmChunk(bytes: ByteArray, sampleRate: Int, onWritten: () -> Unit) {
                writtenPcm += bytes to sampleRate
                onWritten()
            }
            override fun playEncodedChunk(bytes: ByteArray, mediaType: String, onFinished: () -> Unit) { onFinished() }
            override fun stopPlayback() {}
            override fun stopCapture() {}
            override fun release() {}
        }

        val fakeProcessor = object : OnDeviceSpeechProcessor {
            override fun resolveReadiness(prefs: AppPreferences) = OnDeviceVoiceReadiness(
                useLocalAsr = true,
                useLocalTts = true,
                asrDir = File("/tmp/fake_asr"),
                ttsDir = File("/tmp/fake_tts"),
            )
            override suspend fun prewarm(asrDir: File?, ttsDir: File?) {
                prewarmCount += 1
            }
            override suspend fun transcribeWav(asrDir: File, wavBytes: ByteArray): String = "unused"
            override suspend fun synthesizeClause(ttsDir: File, text: String, speed: Float) =
                SynthesizedPcmAudio(byteArrayOf(1, 2), 22050)
            override fun release() {}
        }

        val controller = VoiceCallController(
            voiceTransport = fakeWebRtcTransport,
            audioPort = fakeAudio,
            foregroundGuard = object : CallForegroundGuard {
                override fun start() {}
                override fun stop() {}
            },
            bargeInEvaluator = BargeInEvaluator { _, _, _ -> VoiceBargeInResponse("ignore", "") },
            prefsProvider = { AppPreferences(preferLocalAsr = true, preferLocalTts = true) },
            ensureThreadId = { "thread-webrtc" },
            dispatcher = dispatcher,
            onDeviceProcessor = fakeProcessor,
        )

        controller.startCall("thread-webrtc")
        assertEquals(0, prewarmCount)
        assertTrue(writtenPcm.isEmpty())
        controller.hangUp()
    }

}
