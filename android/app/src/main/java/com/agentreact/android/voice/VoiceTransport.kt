package com.agentreact.android.voice

/**
 * 全双工语音通道下行事件。
 */
sealed interface VoiceTransportEvent {
    data object Connected : VoiceTransportEvent
    data class Transcript(val text: String) : VoiceTransportEvent
    data class AssistantToken(val delta: String) : VoiceTransportEvent
    data class AudioChunk(val seq: Int, val mediaType: String, val bytes: ByteArray) : VoiceTransportEvent
    data object AudioAbort : VoiceTransportEvent
    data class Error(val message: String) : VoiceTransportEvent
    data object Done : VoiceTransportEvent
}
