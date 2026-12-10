package com.agentreact.android.core.network

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject

@Serializable
data class LoginRequest(
    val username: String,
    val password: String,
)

@Serializable
data class LoginResponse(
    @SerialName("access_token") val accessToken: String,
    @SerialName("token_type") val tokenType: String = "bearer",
    val user: UserInfo? = null,
)

@Serializable
data class UserInfo(
    val id: Int,
    val username: String,
    val email: String = "",
    val roles: List<String> = emptyList(),
)

@Serializable
data class ChatThreadItem(
    @SerialName("thread_id") val threadId: String,
    val title: String = "新对话",
    @SerialName("is_pinned") val isPinned: Boolean = false,
    @SerialName("updated_at") val updatedAt: String = "",
)

@Serializable
data class CreateThreadRequest(
    val title: String? = null,
)

@Serializable
data class RenameThreadRequest(
    @SerialName("thread_id") val threadId: String,
    val title: String,
)

@Serializable
data class PinThreadRequest(
    @SerialName("thread_id") val threadId: String,
    val pinned: Boolean,
)

@Serializable
data class DeleteThreadRequest(
    @SerialName("thread_id") val threadId: String,
)

@Serializable
data class KnowledgeSourceItem(
    @SerialName("parent_id") val parentId: String = "",
    @SerialName("kb_id") val kbId: String = "",
    @SerialName("doc_id") val docId: String = "",
    @SerialName("file_name") val fileName: String = "",
    @SerialName("section_path") val sectionPath: List<String> = emptyList(),
    val content: String = "",
)

@Serializable
data class ToolCallItem(
    @SerialName("tool_call_id") val toolCallId: String = "",
    val name: String = "",
    val output: String? = null,
    @SerialName("is_error") val isError: Boolean = false,
    val sources: List<KnowledgeSourceItem> = emptyList(),
)

@Serializable
data class ProgressItem(
    @SerialName("progress_id") val progressId: String = "",
    val text: String = "",
)

@Serializable
data class ComplianceViolationItem(
    @SerialName("violated_rules") val violatedRules: List<String> = emptyList(),
    val notice: String = "",
)

data class AsyncComplianceViolationEvent(
    val threadId: String,
    val messageId: String,
    val notice: String,
    val violatedRules: List<String>,
)

@Serializable
data class ThreadMessageItem(
    val id: String = "",
    val role: String = "assistant",
    val content: String = "",
    val reasoning: String? = null,
    @SerialName("tool_calls") val toolCalls: List<ToolCallItem> = emptyList(),
    val progress: List<ProgressItem> = emptyList(),
    @SerialName("compliance_violation") val complianceViolation: ComplianceViolationItem? = null,
    @SerialName("duration_ms") val durationMs: Long? = null,
)

@Serializable
data class InterruptPayload(
    @SerialName("interrupt_id") val interruptId: String = "",
    val kind: String = "approval",
    val title: String = "",
    val description: String? = null,
    val payload: JsonObject? = null,
)

@Serializable
data class ThreadMessagesResponse(
    @SerialName("thread_id") val threadId: String = "",
    val messages: List<ThreadMessageItem> = emptyList(),
    @SerialName("pending_interrupt") val pendingInterrupt: InterruptPayload? = null,
)

@Serializable
data class ChatStreamRequest(
    @SerialName("thread_id") val threadId: String,
    val message: String,
    @SerialName("kb_ids") val kbIds: List<String> = emptyList(),
    val models: Map<String, String> = emptyMap(),
    @SerialName("voice_mode") val voiceMode: Boolean = false,
)

@Serializable
data class ResumeDecisionPayload(
    val action: String,
    val data: Map<String, String> = emptyMap(),
    val reason: String? = null,
)

@Serializable
data class ChatResumeRequest(
    @SerialName("thread_id") val threadId: String,
    @SerialName("interrupt_id") val interruptId: String,
    val decision: ResumeDecisionPayload,
)

@Serializable
data class KnowledgeDocumentItem(
    @SerialName("doc_id") val docId: String = "",
    val name: String = "",
    val status: String = "ready",
    val enabled: Boolean = true,
)

@Serializable
data class KnowledgeBaseItem(
    @SerialName("kb_id") val kbId: String,
    val name: String,
    val description: String = "",
    val documents: List<KnowledgeDocumentItem> = emptyList(),
) {
    val readyDocCount: Int
        get() = documents.count { it.status == "ready" && it.enabled }
}

@Serializable
data class ModelRoleOption(
    val role: String,
    val label: String,
    val kind: String = "chat",
    val group: String = "graph",
    @SerialName("default_model") val defaultModel: String = "",
    val models: List<String> = emptyList(),
)

@Serializable
data class ModelMetaResponse(
    @SerialName("loaded_models") val loadedModels: List<String> = emptyList(),
    val roles: Map<String, String> = emptyMap(),
    @SerialName("role_options") val roleOptions: List<ModelRoleOption> = emptyList(),
    @SerialName("model_labels") val modelLabels: Map<String, String> = emptyMap(),
)

@Serializable
data class AnnouncementItem(
    val id: String,
    val title: String,
    val content: String,
    val level: String = "info",
    val published: Boolean = true,
    @SerialName("created_at") val createdAt: String = "",
    @SerialName("updated_at") val updatedAt: String = "",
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

// ==================== 模型配置控制台 DTO ====================

@Serializable
data class OkResponse(
    val ok: Boolean = true,
)

@Serializable
data class ModelSaveResponse(
    val ok: Boolean = true,
    @SerialName("reindex_documents") val reindexDocuments: Int = 0,
)

@Serializable
data class ImportBailianResponse(
    val ok: Boolean = true,
    @SerialName("added_models") val addedModels: Int = 0,
)

@Serializable
data class ProviderViewItem(
    val name: String,
    val label: String,
    val kinds: List<String> = emptyList(),
    @SerialName("requires_api_key") val requiresApiKey: Boolean = true,
    @SerialName("default_base_url") val defaultBaseUrl: String = "",
)

@Serializable
data class PlatformViewItem(
    val id: String,
    val name: String,
    val provider: String,
    @SerialName("base_url") val baseUrl: String? = null,
    @SerialName("has_api_key") val hasApiKey: Boolean = false,
)

@Serializable
data class ModelViewItem(
    val id: String,
    @SerialName("display_name") val displayName: String,
    @SerialName("upstream_name") val upstreamName: String,
    @SerialName("platform_id") val platformId: String,
    val kind: String = "chat",
    val enabled: Boolean = true,
    val temperature: Float? = null,
    @SerialName("max_tokens") val maxTokens: Int? = null,
    @SerialName("disable_thinking") val disableThinking: Boolean = false,
    val dimensions: Int? = null,
    @SerialName("quota_total") val quotaTotal: Long? = null,
    @SerialName("quota_used") val quotaUsed: Long = 0L,
    @SerialName("quota_remaining") val quotaRemaining: Long? = null,
    @SerialName("quota_unit") val quotaUnit: String? = null,
    @SerialName("quota_exhausted") val quotaExhausted: Boolean = false,
)

@Serializable
data class RoleViewItem(
    val role: String,
    val label: String,
    val kind: String = "chat",
    val group: String = "graph",
    @SerialName("model_id") val modelId: String = "",
)

@Serializable
data class ModelConsoleResponse(
    @SerialName("can_manage") val canManage: Boolean = false,
    val models: List<ModelViewItem> = emptyList(),
    val platforms: List<PlatformViewItem> = emptyList(),
    val providers: List<ProviderViewItem> = emptyList(),
    val roles: List<RoleViewItem> = emptyList(),
)

@Serializable
data class PlatformCreateRequest(
    val name: String,
    val provider: String,
    @SerialName("base_url") val baseUrl: String? = null,
    @SerialName("api_key") val apiKey: String? = null,
)

@Serializable
data class PlatformDeleteRequest(
    val id: String,
    val force: Boolean = false,
)

@Serializable
data class PlatformKeyRequest(
    val id: String,
)

@Serializable
data class ModelCreateRequest(
    @SerialName("display_name") val displayName: String,
    @SerialName("upstream_name") val upstreamName: String,
    @SerialName("platform_id") val platformId: String,
    val kind: String,
    val enabled: Boolean = true,
    val temperature: Float? = null,
    @SerialName("max_tokens") val maxTokens: Int? = null,
    @SerialName("disable_thinking") val disableThinking: Boolean = false,
    val dimensions: Int? = null,
)

@Serializable
data class ModelUpdateRequest(
    val id: String,
    @SerialName("display_name") val displayName: String,
    @SerialName("upstream_name") val upstreamName: String,
    @SerialName("platform_id") val platformId: String,
    val kind: String,
    val enabled: Boolean = true,
    val temperature: Float? = null,
    @SerialName("max_tokens") val maxTokens: Int? = null,
    @SerialName("disable_thinking") val disableThinking: Boolean = false,
    val dimensions: Int? = null,
)

@Serializable
data class ModelDeleteRequest(
    val id: String,
    val force: Boolean = false,
)

@Serializable
data class RoleUpdateRequest(
    val role: String,
    @SerialName("model_id") val modelId: String,
)
