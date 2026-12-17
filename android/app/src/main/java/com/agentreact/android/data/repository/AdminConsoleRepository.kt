package com.agentreact.android.data.repository

import com.agentreact.android.core.network.AnalyticsOverviewResponse
import com.agentreact.android.core.network.AnnouncementItem
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.ConsolePermissionItem
import com.agentreact.android.core.network.ConsoleRoleItem
import com.agentreact.android.core.network.ConsoleUserItem
import com.agentreact.android.core.network.CreateAnnouncementRequest
import com.agentreact.android.core.network.CreateMailAccountRequest
import com.agentreact.android.core.network.CreateRoleRequest
import com.agentreact.android.core.network.DeleteRoleRequest
import com.agentreact.android.core.network.DeleteUserRequest
import com.agentreact.android.core.network.MailAccountItem
import com.agentreact.android.core.network.ManagedApiItem
import com.agentreact.android.core.network.OkResponse
import com.agentreact.android.core.network.ResetSystemPromptRequest
import com.agentreact.android.core.network.RevokeSessionsResponse
import com.agentreact.android.core.network.RevokeUserSessionsRequest
import com.agentreact.android.core.network.SetUserStatusRequest
import com.agentreact.android.core.network.SwitchTtsEngineRequest
import com.agentreact.android.core.network.SwitchTtsEngineResponse
import com.agentreact.android.core.network.SystemPromptItem
import com.agentreact.android.core.network.TestMailAccountRequest
import com.agentreact.android.core.network.ToggleMailAccountRequest
import com.agentreact.android.core.network.ToggleManagedApiRequest
import com.agentreact.android.core.network.TtsEnginesResponse
import com.agentreact.android.core.network.TtsPowerRequest
import com.agentreact.android.core.network.TtsPowerResponse
import com.agentreact.android.core.network.UpdateAnnouncementRequest
import com.agentreact.android.core.network.UpdateMailAccountRequest
import com.agentreact.android.core.network.UpdateRoleRequest
import com.agentreact.android.core.network.UpdateSystemPromptRequest
import com.agentreact.android.core.network.UpdateUserRequest
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import java.net.URLEncoder

/**
 * 系统管理控制台领域仓储：
 * - 统一对接 Rust 网关 `/announcements`、`/admin/announcements`、`/admin/users`、`/admin/roles`、
 *   `/admin/settings` 与 `/admin/mail-accounts` RESTful 路由。
 */
class AdminConsoleRepository(
    private val transport: AuthorizedHttpTransport,
) {
    private fun encodeSegment(value: String): String =
        URLEncoder.encode(value, Charsets.UTF_8.name()).replace("+", "%20")

    suspend fun fetchAnalytics(days: Int = 7, forceRefresh: Boolean = false): AnalyticsOverviewResponse {
        val suffix = if (forceRefresh) "&force_refresh=true" else ""
        return transport.getJson("/console/analytics/overview?days=$days$suffix")
    }

    private fun decryptUserSecret(user: ConsoleUserItem): ConsoleUserItem {
        val sealed = user.password
        if (sealed.isNullOrBlank()) return user
        return user.copy(password = transport.decryptSecretEnvelope(sealed))
    }

    private fun decryptMailSecret(account: MailAccountItem): MailAccountItem {
        val sealed = account.password
        if (sealed.isNullOrBlank()) return account
        return account.copy(password = transport.decryptSecretEnvelope(sealed))
    }

    suspend fun fetchUsers(): List<ConsoleUserItem> =
        transport.getJson<List<ConsoleUserItem>>("/admin/users", withClientPubkey = true)
            .map(::decryptUserSecret)

    suspend fun updateUser(request: UpdateUserRequest): ConsoleUserItem =
        decryptUserSecret(
            transport.postJson("/console/users/update", request, withClientPubkey = true),
        )

    suspend fun setUserStatus(userId: Int, status: String): ConsoleUserItem =
        decryptUserSecret(
            transport.postJson(
                "/console/users/set-status",
                SetUserStatusRequest(userId = userId, status = status),
                withClientPubkey = true,
            ),
        )

    suspend fun revokeUserSessions(userId: Int): RevokeSessionsResponse =
        transport.postJson("/console/users/revoke-sessions", RevokeUserSessionsRequest(userId = userId))

    suspend fun deleteUser(userId: Int): OkResponse =
        transport.postJson("/console/users/delete", DeleteUserRequest(userId = userId))

    suspend fun fetchPermissions(): List<ConsolePermissionItem> =
        transport.getJson("/console/permissions")

    suspend fun fetchRoles(): List<ConsoleRoleItem> =
        transport.getJson("/admin/roles")

    suspend fun createRole(request: CreateRoleRequest): ConsoleRoleItem =
        transport.postJson("/console/roles/create", request)

    suspend fun updateRole(request: UpdateRoleRequest): ConsoleRoleItem =
        transport.postJson("/console/roles/update", request)

    suspend fun deleteRole(code: String): OkResponse =
        transport.postJson("/console/roles/delete", DeleteRoleRequest(code = code))

    suspend fun fetchApis(): List<ManagedApiItem> =
        transport.getJson("/console/apis")

    suspend fun toggleApi(key: String, enabled: Boolean): ManagedApiItem =
        transport.postJson("/console/apis/toggle", ToggleManagedApiRequest(key = key, enabled = enabled))

    suspend fun fetchPrompts(): List<SystemPromptItem> =
        transport.getJson("/console/prompts")

    suspend fun updatePrompt(key: String, content: String): SystemPromptItem =
        transport.postJson("/console/prompts/update", UpdateSystemPromptRequest(key = key, content = content))

    suspend fun resetPrompt(key: String): SystemPromptItem =
        transport.postJson("/console/prompts/reset", ResetSystemPromptRequest(key = key))

    suspend fun fetchSystemSettings(): JsonElement =
        transport.getJson("/admin/settings")

    suspend fun patchSystemSettings(rawJson: String): JsonElement =
        transport.patchRawJson("/admin/settings", rawJson)

    suspend fun fetchMailAccounts(): List<MailAccountItem> =
        transport.getJson<List<MailAccountItem>>("/admin/mail-accounts", withClientPubkey = true)
            .map(::decryptMailSecret)

    suspend fun createMailAccount(request: CreateMailAccountRequest): MailAccountItem =
        decryptMailSecret(
            transport.postJson("/admin/mail-accounts", request, withClientPubkey = true),
        )

    suspend fun updateMailAccount(request: UpdateMailAccountRequest): MailAccountItem =
        decryptMailSecret(
            transport.postJson("/console/mail-accounts/update", request, withClientPubkey = true),
        )

    suspend fun toggleMailAccount(id: String, enabled: Boolean): MailAccountItem =
        decryptMailSecret(
            transport.postJson(
                "/console/mail-accounts/toggle",
                ToggleMailAccountRequest(id = id, enabled = enabled),
                withClientPubkey = true,
            ),
        )

    suspend fun testMailAccount(id: String, toEmail: String): MailAccountItem =
        decryptMailSecret(
            transport.postJson(
                "/console/mail-accounts/test",
                TestMailAccountRequest(id = id, toEmail = toEmail),
                withClientPubkey = true,
            ),
        )

    suspend fun deleteMailAccount(id: String): OkResponse =
        transport.deleteJson("/admin/mail-accounts/${encodeSegment(id)}")

    suspend fun fetchAnnouncements(): List<AnnouncementItem> =
        transport.getJson("/admin/announcements")

    suspend fun fetchActiveAnnouncements(): List<AnnouncementItem> =
        transport.getJson("/announcements")

    suspend fun createAnnouncement(request: CreateAnnouncementRequest): AnnouncementItem =
        transport.postJson("/admin/announcements", request)

    suspend fun updateAnnouncement(request: UpdateAnnouncementRequest): AnnouncementItem {
        val body = buildJsonObject {
            put("title", JsonPrimitive(request.title))
            put("content", JsonPrimitive(request.content))
            put("level", JsonPrimitive(request.level))
            put("published", JsonPrimitive(request.published))
        }.toString()
        return transport.patchRawJson("/admin/announcements/${encodeSegment(request.id)}", body)
    }

    suspend fun toggleAnnouncement(id: String, published: Boolean): AnnouncementItem {
        val body = buildJsonObject {
            put("published", JsonPrimitive(published))
        }.toString()
        return transport.patchRawJson("/admin/announcements/${encodeSegment(id)}", body)
    }

    suspend fun deleteAnnouncement(id: String): OkResponse =
        transport.deleteJson("/admin/announcements/${encodeSegment(id)}")

    suspend fun fetchTtsEngines(): TtsEnginesResponse =
        transport.getJson("/console/tts/engines")

    suspend fun switchTtsEngine(engine: String): SwitchTtsEngineResponse =
        transport.postJson("/console/tts/switch", SwitchTtsEngineRequest(engine = engine))

    suspend fun powerTtsEngine(action: String): TtsPowerResponse =
        transport.postJson("/console/tts/power", TtsPowerRequest(action = action))
}
