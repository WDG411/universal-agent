package com.agentreact.android.voice

import com.agentreact.android.core.network.VoiceBargeInResponse
import kotlinx.coroutines.flow.Flow

sealed interface VoiceTransportEvent {
    data class Transcript(val text: String) : VoiceTransportEvent
    data class AssistantToken(val delta: String) : VoiceTransportEvent
    data class AudioChunk(val seq: Int, val mediaType: String, val bytes: ByteArray) : VoiceTransportEvent
    data object AudioAbort : VoiceTransportEvent
    data class Error(val message: String) : VoiceTransportEvent
    data object Done : VoiceTransportEvent
}

data class VoiceTurnRequest(
    val threadId: String,
    val asrModelId: String,
    val voiceId: String?,
    val systemModelId: String?,
    val speed: Float,
    val kbIds: Set<String>,
    val wavBytes: ByteArray? = null,
    val preTranscribedText: String? = null,
)

/**
 * 语音通话传输层统一抽象：
 * - 一期由 SseVoiceTransport 对接现有 POST /api/voice/chat/stream + POST /api/voice/barge-in；
 * - 二期直接替换为 WebRtcVoiceTransport（LiveKit Android SDK / libwebrtc），上层 UI 与状态机零改动。
 */
interface VoiceTransport {
    val transportLabel: String

    fun streamTurn(request: VoiceTurnRequest): Flow<VoiceTransportEvent>

    suspend fun evaluateBargeIn(
        asrModelId: String,
        wavBytes: ByteArray,
        speakingContext: String,
    ): VoiceBargeInResponse

    fun cancelActiveTurn()
}
