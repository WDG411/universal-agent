package com.agentreact.android.core.network

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
data class LoginRequest(
    val identifier: String,
    val password: String,
)

@Serializable
data class LoginResponse(
    @SerialName("access_token") val accessToken: String,
    @SerialName("token_type") val tokenType: String = "bearer",
)

@Serializable
data class UserInfo(
    val id: Int,
    val username: String,
    val email: String = "",
)

@Serializable
data class ChatThreadItem(
    @SerialName("thread_id") val threadId: String,
    val title: String = "新对话",
    @SerialName("updated_at") val updatedAt: String = "",
    val pinned: Boolean = false,
)

@Serializable
data class CreateThreadRequest(
    val title: String? = null,
)

@Serializable
data class ThreadMessageItem(
    val id: String = "",
    val role: String = "assistant",
    val content: String = "",
)

@Serializable
data class ThreadMessagesResponse(
    val messages: List<ThreadMessageItem> = emptyList(),
)

@Serializable
data class KnowledgeBaseItem(
    @SerialName("kb_id") val kbId: String,
    val name: String,
    val description: String = "",
    @SerialName("doc_count") val docCount: Int = 0,
)

@Serializable
data class VoiceModelOption(
    val id: String,
    val label: String,
    @SerialName("is_free") val isFree: Boolean = false,
)

@Serializable
data class VoiceProfile(
    val id: String,
    @SerialName("model_id") val modelId: String,
    val name: String,
    val status: String,
    @SerialName("is_local") val isLocal: Boolean = false,
)

@Serializable
data class VoiceConfiguration(
    @SerialName("asr_models") val asrModels: List<VoiceModelOption> = emptyList(),
    @SerialName("tts_models") val ttsModels: List<VoiceModelOption> = emptyList(),
    val voices: List<VoiceProfile> = emptyList(),
    @SerialName("system_voices") val systemVoices: List<VoiceModelOption> = emptyList(),
)

@Serializable
data class VoiceBargeInResponse(
    val action: String,
    val text: String = "",
    val reason: String = "",
)
