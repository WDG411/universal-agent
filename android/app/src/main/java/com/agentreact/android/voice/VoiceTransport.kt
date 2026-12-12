package com.agentreact.android.voice

import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.VoiceBargeInResponse
import kotlinx.coroutines.CoroutineScope

/**
 * 全双工语音通道下行事件。
 */
sealed interface VoiceTransportEvent {
    data object Connected : VoiceTransportEvent
    data object Reconnecting : VoiceTransportEvent
    data object Reconnected : VoiceTransportEvent
    data class ConnectionQualityChanged(val quality: String) : VoiceTransportEvent
    data class PartialTranscript(val text: String) : VoiceTransportEvent
    data class Transcript(val text: String) : VoiceTransportEvent
    data class AssistantToken(val delta: String) : VoiceTransportEvent
    data class AudioChunk(val seq: Int, val mediaType: String, val bytes: ByteArray) : VoiceTransportEvent
    data object AudioAbort : VoiceTransportEvent
    data class Error(val message: String) : VoiceTransportEvent
    data object Done : VoiceTransportEvent
    data class TransportModeChanged(val label: String, val managesNativeAudio: Boolean) : VoiceTransportEvent
    data class LocalAudioState(val speaking: Boolean, val amplitude: Float) : VoiceTransportEvent
    data class RemoteSpeakingChanged(val speaking: Boolean) : VoiceTransportEvent
}

/**
 * 全双工语音传输层契约（生产环境由 [WsVoiceTransport] 实现，单测可注入 Fake）。
 */
interface VoiceTransport {
    fun connect(
        threadId: String,
        prefs: AppPreferences,
        clientAsr: Boolean = false,
        onCapturedAudio: ((samples: FloatArray, sampleRate: Int, rmsAmplitude: Float) -> Unit)? = null,
        onEvent: (VoiceTransportEvent) -> Unit,
    )

    fun prefersNativeAudio(prefs: AppPreferences): Boolean = false
    fun updateSessionConfig(prefs: AppPreferences) {}
    fun setMuted(muted: Boolean) {}
    fun setAudioRoute(route: AudioRoute) {}
    fun setRemoteAudioVolume(volume: Float) {}
    fun sendPcmFrame(pcmBytes: ByteArray)
    fun commitSpeech()
    fun sendTextTurn(text: String)
    fun sendInterrupt()
    fun close()
}

/**
 * 语音采集与播报音频端口契约（生产环境由 [com.agentreact.android.core.audio.NativeAudioEngine] 实现）。
 */
interface VoiceAudioPort {
    fun configureCommunicationAudio(route: AudioRoute)
    fun setMuted(isMuted: Boolean)
    fun setPlaybackVolume(volume: Float)
    fun startCapture(
        scope: CoroutineScope,
        onAmplitude: (Float) -> Unit,
        onSpeakingChanged: (Boolean) -> Unit,
        onPcmFrame: ((ByteArray) -> Unit)? = null,
        onError: ((String) -> Unit)? = null,
        onUtteranceCaptured: (wavBytes: ByteArray, durationSec: Float, rms: Float) -> Unit,
    )

    fun writePcmChunk(bytes: ByteArray, sampleRate: Int, onWritten: () -> Unit)
    fun playEncodedChunk(bytes: ByteArray, mediaType: String, onFinished: () -> Unit)
    fun stopPlayback()
    fun stopCapture()
    fun release()
}

/**
 * 语音通话前台保活服务守卫契约（隔离 Android Service 启动/停止副作用）。
 */
interface CallForegroundGuard {
    fun start()
    fun stop()
}

/**
 * 两层语义打断评估函数接口（替代原 WsVoiceTransport 中的浅透传）。
 */
fun interface BargeInEvaluator {
    suspend fun evaluate(
        asrModelId: String,
        wavBytes: ByteArray,
        speakingContext: String,
    ): VoiceBargeInResponse
}
