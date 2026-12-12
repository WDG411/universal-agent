package com.agentreact.android.voice

import com.agentreact.android.core.audio.AudioRoute
import com.agentreact.android.core.network.AppPreferences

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
    data object AudioAbort : VoiceTransportEvent
    data class Error(val message: String) : VoiceTransportEvent
    data object Done : VoiceTransportEvent
    data class TransportModeChanged(val label: String, val managesNativeAudio: Boolean) : VoiceTransportEvent
    data class LocalAudioState(val speaking: Boolean, val amplitude: Float) : VoiceTransportEvent
    data class RemoteSpeakingChanged(val speaking: Boolean) : VoiceTransportEvent
}

/**
 * 全双工语音传输层契约（生产环境由 [LiveKitVoiceTransport] 实现，单测可注入 Fake）。
 */
interface VoiceTransport {
    fun connect(
        threadId: String,
        prefs: AppPreferences,
        clientAsr: Boolean = false,
        onCapturedAudio: ((samples: FloatArray, sampleRate: Int, rmsAmplitude: Float) -> Unit)? = null,
        onEvent: (VoiceTransportEvent) -> Unit,
    )

    fun updateSessionConfig(prefs: AppPreferences) {}
    fun setMuted(muted: Boolean) {}
    fun setAudioRoute(route: AudioRoute) {}
    fun setRemoteAudioVolume(volume: Float) {}
    fun sendTextTurn(text: String)
    fun sendInterrupt()
    fun close()
    fun release() {
        close()
    }
}

/**
 * 语音通话前台保活服务守卫契约（隔离 Android Service 启动/停止副作用）。
 */
interface CallForegroundGuard {
    fun start()
    fun stop()
}
