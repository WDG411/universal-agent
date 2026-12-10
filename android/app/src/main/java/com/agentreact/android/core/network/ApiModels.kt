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
    val permissions: List<String> = emptyList(),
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
    @SerialName("size_bytes") val sizeBytes: Long = 0L,
    @SerialName("file_type") val fileType: String = "",
    @SerialName("parent_chunks") val parentChunks: Int = 0,
    @SerialName("child_chunks") val childChunks: Int = 0,
    val status: String = "ready",
    val enabled: Boolean = true,
    @SerialName("error_message") val errorMessage: String? = null,
    @SerialName("ingest_stage") val ingestStage: String? = null,
    @SerialName("pages_done") val pagesDone: Int? = null,
    @SerialName("pages_total") val pagesTotal: Int? = null,
    @SerialName("uploaded_at") val uploadedAt: String = "",
)

@Serializable
data class CreateKnowledgeBaseRequest(
    val name: String,
    val description: String = "",
)

@Serializable
data class UpdateKnowledgeBaseRequest(
    @SerialName("kb_id") val kbId: String,
    val name: String,
    val description: String = "",
)

@Serializable
data class DeleteKnowledgeBaseRequest(
    @SerialName("kb_id") val kbId: String,
)

@Serializable
data class IngestDocumentRequest(
    @SerialName("doc_id") val docId: String,
)

@Serializable
data class RetryDocumentRequest(
    @SerialName("doc_id") val docId: String,
)

@Serializable
data class ToggleDocumentRequest(
    @SerialName("doc_id") val docId: String,
    val enabled: Boolean,
)

@Serializable
data class DeleteDocumentRequest(
    @SerialName("doc_id") val docId: String,
)

@Serializable
data class RetrievePreviewRequest(
    val query: String,
    @SerialName("kb_ids") val kbIds: List<String>,
    @SerialName("top_k") val topK: Int? = null,
)

@Serializable
data class RetrievedChunkItem(
    @SerialName("parent_id") val parentId: String = "",
    @SerialName("kb_id") val kbId: String = "",
    @SerialName("doc_id") val docId: String = "",
    @SerialName("file_name") val fileName: String = "",
    @SerialName("section_path") val sectionPath: List<String> = emptyList(),
    val content: String = "",
    val score: Double = 0.0,
)

@Serializable
data class KnowledgeRetrievalConfig(
    @SerialName("chunk_strategy") val chunkStrategy: String = "parent_child_markdown",
    @SerialName("child_chunk_size") val childChunkSize: Int = 500,
    @SerialName("child_chunk_overlap") val childChunkOverlap: Int = 50,
    @SerialName("embedding_model") val embeddingModel: String = "",
    @SerialName("hybrid_bm25") val hybridBm25: Boolean = true,
    @SerialName("rerank_enabled") val rerankEnabled: Boolean = true,
    @SerialName("rerank_model") val rerankModel: String = "",
    @SerialName("top_k") val topK: Int = 4,
    @SerialName("query_strategy") val queryStrategy: String = "single",
)

@Serializable
data class UpdateKnowledgeConfigRequest(
    @SerialName("kb_id") val kbId: String,
    val config: KnowledgeRetrievalConfig,
)

@Serializable
data class KnowledgeBaseItem(
    @SerialName("kb_id") val kbId: String,
    val name: String,
    val description: String = "",
    val config: KnowledgeRetrievalConfig = KnowledgeRetrievalConfig(),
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

// ==================== 系统管理控制台 DTO ====================

@Serializable
data class AnalyticsRealtimeSummary(
    @SerialName("online_users_5m") val onlineUsers5m: Int = 0,
    @SerialName("today_dau") val todayDau: Int = 0,
    @SerialName("today_chat_runs") val todayChatRuns: Int = 0,
    @SerialName("today_api_requests") val todayApiRequests: Int = 0,
    @SerialName("active_sessions") val activeSessions: Int = 0,
    @SerialName("redis_connected") val redisConnected: Boolean = false,
)

@Serializable
data class AnalyticsTotalsSummary(
    @SerialName("total_users") val totalUsers: Int = 0,
    @SerialName("active_users") val activeUsers: Int = 0,
    @SerialName("total_threads") val totalThreads: Int = 0,
    @SerialName("total_runs") val totalRuns: Int = 0,
    @SerialName("total_knowledge_bases") val totalKnowledgeBases: Int = 0,
    @SerialName("total_documents") val totalDocuments: Int = 0,
    @SerialName("ready_documents") val readyDocuments: Int = 0,
    @SerialName("enabled_mail_accounts") val enabledMailAccounts: Int = 0,
    @SerialName("published_announcements") val publishedAnnouncements: Int = 0,
    @SerialName("total_models") val totalModels: Int = 0,
    @SerialName("total_platforms") val totalPlatforms: Int = 0,
    @SerialName("avg_run_duration_ms") val avgRunDurationMs: Long = 0L,
)

@Serializable
data class DailyMetricPoint(
    val date: String = "",
    @SerialName("active_users") val activeUsers: Int = 0,
    @SerialName("new_users") val newUsers: Int = 0,
    @SerialName("chat_runs") val chatRuns: Int = 0,
    @SerialName("chat_runs_completed") val chatRunsCompleted: Int = 0,
    @SerialName("chat_runs_failed") val chatRunsFailed: Int = 0,
    @SerialName("documents_uploaded") val documentsUploaded: Int = 0,
    @SerialName("mail_sent") val mailSent: Int = 0,
    @SerialName("mail_failed") val mailFailed: Int = 0,
    @SerialName("api_requests") val apiRequests: Int = 0,
)

@Serializable
data class AnalyticsOverviewResponse(
    val days: Int = 7,
    @SerialName("generated_at") val generatedAt: String = "",
    val realtime: AnalyticsRealtimeSummary = AnalyticsRealtimeSummary(),
    val totals: AnalyticsTotalsSummary = AnalyticsTotalsSummary(),
    @SerialName("daily_series") val dailySeries: List<DailyMetricPoint> = emptyList(),
)

@Serializable
data class ConsoleUserItem(
    val id: Int,
    val username: String,
    val email: String = "",
    val status: String = "active",
    val roles: List<String> = emptyList(),
    @SerialName("active_sessions") val activeSessions: Int = 0,
    @SerialName("created_at") val createdAt: String = "",
)

@Serializable
data class SetUserStatusRequest(
    @SerialName("user_id") val userId: Int,
    val status: String,
)

@Serializable
data class RevokeUserSessionsRequest(
    @SerialName("user_id") val userId: Int,
)

@Serializable
data class RevokeSessionsResponse(
    val ok: Boolean = true,
    @SerialName("revoked_sessions") val revokedSessions: Int = 0,
)

@Serializable
data class DeleteUserRequest(
    @SerialName("user_id") val userId: Int,
)

@Serializable
data class ConsoleRoleItem(
    val code: String,
    val name: String,
    val description: String = "",
    @SerialName("is_system") val isSystem: Boolean = false,
    val permissions: List<String> = emptyList(),
    @SerialName("user_count") val userCount: Int = 0,
    @SerialName("created_at") val createdAt: String = "",
)

@Serializable
data class DeleteRoleRequest(
    val code: String,
)

@Serializable
data class ManagedApiItem(
    val key: String,
    val method: String = "GET",
    val path: String = "",
    val name: String = "",
    val description: String = "",
    val enabled: Boolean = true,
)

@Serializable
data class ToggleManagedApiRequest(
    val key: String,
    val enabled: Boolean,
)

@Serializable
data class SystemPromptItem(
    val key: String,
    val name: String,
    val role: String = "normal",
    val description: String = "",
    val content: String = "",
    @SerialName("default_content") val defaultContent: String = "",
    @SerialName("is_customized") val isCustomized: Boolean = false,
    @SerialName("allow_empty") val allowEmpty: Boolean = false,
)

@Serializable
data class UpdateSystemPromptRequest(
    val key: String,
    val content: String,
)

@Serializable
data class ResetSystemPromptRequest(
    val key: String,
)

@Serializable
data class MailAccountItem(
    val id: String,
    val name: String,
    @SerialName("smtp_host") val smtpHost: String = "",
    @SerialName("smtp_port") val smtpPort: Int = 465,
    @SerialName("use_tls") val useTls: Boolean = true,
    val username: String = "",
    @SerialName("from_email") val fromEmail: String = "",
    @SerialName("from_name") val fromName: String = "",
    val enabled: Boolean = true,
    val priority: Int = 0,
    @SerialName("last_error") val lastError: String? = null,
)

@Serializable
data class ToggleMailAccountRequest(
    val id: String,
    val enabled: Boolean,
)

@Serializable
data class DeleteMailAccountRequest(
    val id: String,
)

@Serializable
data class TestMailAccountRequest(
    val id: String,
    @SerialName("to_email") val toEmail: String,
)

@Serializable
data class CreateAnnouncementRequest(
    val title: String,
    val content: String,
    val level: String = "info",
    val published: Boolean = true,
)

@Serializable
data class UpdateAnnouncementRequest(
    val id: String,
    val title: String,
    val content: String,
    val level: String = "info",
    val published: Boolean = true,
)

@Serializable
data class ToggleAnnouncementRequest(
    val id: String,
    val published: Boolean,
)

@Serializable
data class DeleteAnnouncementRequest(
    val id: String,
)
