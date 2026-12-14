@file:OptIn(kotlinx.serialization.ExperimentalSerializationApi::class)

package com.agentreact.android.core.network

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonNames

@Serializable
data class VoiceModelOption(
    val id: String,
    val label: String,
    @SerialName("is_free") val isFree: Boolean = false,
)

@Serializable
data class VoiceProfile(
    val id: String,
    @SerialName("model_id") val modelId: String = "",
    val name: String = "",
    val status: String = "ready",
    @SerialName("is_local") val isLocal: Boolean = false,
)

@Serializable
data class VoiceConfiguration(
    @SerialName("asr_models") val asrModels: List<VoiceModelOption> = emptyList(),
    @SerialName("tts_models") val ttsModels: List<VoiceModelOption> = emptyList(),
    val voices: List<VoiceProfile> = emptyList(),
    @SerialName("system_voices") val systemVoices: List<VoiceModelOption> = emptyList(),
    @SerialName("default_voice") val defaultVoice: String? = null,
)

@Serializable
data class VoicePreviewRequest(
    @SerialName("voice_id") val voiceId: String? = null,
    @SerialName("system_model_id") val systemModelId: String? = null,
    val speed: Float = 1.0f,
    val text: String? = null,
)

@Serializable
data class VoiceBargeInResponse(
    val action: String,
    val text: String = "",
    val reason: String = "",
)

@Serializable
data class VoiceWebRtcSessionRequest(
    @SerialName("thread_id") val threadId: String? = null,
    @SerialName("conversation_id") val conversationId: String? = threadId,
    @SerialName("asr_model_id") val asrModelId: String? = null,
    @SerialName("asr_mode") val asrMode: String = "dual",
    @SerialName("voice_id") val voiceId: String? = null,
    @SerialName("system_model_id") val systemModelId: String? = null,
    val speed: Float = 1.0f,
    @SerialName("kb_ids") val kbIds: List<String> = emptyList(),
    val models: Map<String, String> = emptyMap(),
    @SerialName("client_asr") val clientAsr: Boolean = false,
    @SerialName("client_tts") val clientTts: Boolean = false,
)

@Serializable
data class VoiceWebRtcSessionResponse(
    @JsonNames("livekit_url", "url")
    val url: String = "",
    @JsonNames("room_name", "room")
    val room: String = "",
    val token: String = "",
    val identity: String = "",
    @SerialName("session_id") val sessionId: String = "",
)
