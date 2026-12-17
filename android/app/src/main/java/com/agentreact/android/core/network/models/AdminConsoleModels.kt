package com.agentreact.android.core.network

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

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
    val password: String? = null,
    val status: String = "active",
    val role: String = "",
    val roles: List<String> = emptyList(),
    @SerialName("active_sessions") val activeSessions: Int = 0,
    @SerialName("created_at") val createdAt: String = "",
)

@Serializable
data class UpdateUserRequest(
    @SerialName("user_id") val userId: Int,
    val username: String,
    val email: String,
    @SerialName("role_code") val roleCode: String,
    val status: String,
    val password: String? = null,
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
data class ConsolePermissionItem(
    val code: String,
    val group: String = "",
    val description: String = "",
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
data class CreateRoleRequest(
    val code: String,
    val name: String,
    val description: String = "",
    val permissions: List<String> = emptyList(),
)

@Serializable
data class UpdateRoleRequest(
    val code: String,
    val name: String,
    val description: String = "",
    val permissions: List<String> = emptyList(),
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
    val password: String? = null,
    @SerialName("from_email") val fromEmail: String = "",
    @SerialName("from_name") val fromName: String = "",
    val enabled: Boolean = true,
    val priority: Int = 0,
    @SerialName("last_error") val lastError: String? = null,
)

@Serializable
data class CreateMailAccountRequest(
    val name: String,
    @SerialName("smtp_host") val smtpHost: String,
    @SerialName("smtp_port") val smtpPort: Int = 465,
    @SerialName("use_tls") val useTls: Boolean = true,
    val username: String,
    val password: String,
    @SerialName("from_email") val fromEmail: String,
    @SerialName("from_name") val fromName: String = "Universal Agent",
    val enabled: Boolean = true,
    val priority: Int = 100,
)

@Serializable
data class UpdateMailAccountRequest(
    val id: String,
    val name: String,
    @SerialName("smtp_host") val smtpHost: String,
    @SerialName("smtp_port") val smtpPort: Int = 465,
    @SerialName("use_tls") val useTls: Boolean = true,
    val username: String,
    val password: String? = null,
    @SerialName("from_email") val fromEmail: String,
    @SerialName("from_name") val fromName: String = "Universal Agent",
    val enabled: Boolean = true,
    val priority: Int = 100,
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

@Serializable
data class TtsEngineOption(
    val id: String,
    val label: String = "",
    val available: Boolean = true,
)

@Serializable
data class TtsLiveHealth(
    val status: String = "offline",
    val loaded: Boolean = false,
    val engine: String? = null,
    val model: String? = null,
    @SerialName("sample_rate") val sampleRate: Int = 24000,
    @SerialName("native_sample_rate") val nativeSampleRate: Int = 24000,
    val speakers: List<String> = emptyList(),
    val error: String? = null,
)

@Serializable
data class TtsEnginesResponse(
    @SerialName("active_engine") val activeEngine: String = "",
    @SerialName("service_active") val serviceActive: Boolean = true,
    val engines: List<TtsEngineOption> = emptyList(),
    val live: TtsLiveHealth = TtsLiveHealth(),
)

@Serializable
data class SwitchTtsEngineRequest(
    val engine: String,
)

@Serializable
data class SwitchTtsEngineResponse(
    val accepted: Boolean = true,
    val engine: String = "",
    val message: String = "",
)

@Serializable
data class TtsPowerRequest(
    val action: String,
)

@Serializable
data class TtsPowerResponse(
    val accepted: Boolean = true,
    val action: String = "",
    @SerialName("service_active") val serviceActive: Boolean = false,
    val message: String = "",
)
