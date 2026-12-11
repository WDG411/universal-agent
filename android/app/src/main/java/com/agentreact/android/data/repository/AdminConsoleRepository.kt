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
import com.agentreact.android.core.network.DeleteAnnouncementRequest
import com.agentreact.android.core.network.DeleteMailAccountRequest
import com.agentreact.android.core.network.DeleteRoleRequest
import com.agentreact.android.core.network.DeleteUserRequest
import com.agentreact.android.core.network.MailAccountItem
import com.agentreact.android.core.network.ManagedApiItem
import com.agentreact.android.core.network.OkResponse
import com.agentreact.android.core.network.ResetSystemPromptRequest
import com.agentreact.android.core.network.RevokeSessionsResponse
import com.agentreact.android.core.network.RevokeUserSessionsRequest
import com.agentreact.android.core.network.SetUserStatusRequest
import com.agentreact.android.core.network.SystemPromptItem
import com.agentreact.android.core.network.TestMailAccountRequest
import com.agentreact.android.core.network.ToggleAnnouncementRequest
import com.agentreact.android.core.network.ToggleMailAccountRequest
import com.agentreact.android.core.network.ToggleManagedApiRequest
import com.agentreact.android.core.network.UpdateAnnouncementRequest
import com.agentreact.android.core.network.UpdateMailAccountRequest
import com.agentreact.android.core.network.UpdateRoleRequest
import com.agentreact.android.core.network.UpdateSystemPromptRequest
import com.agentreact.android.core.network.UpdateUserRequest

/**
 * 系统管理控制台领域仓储：
 * - 统一承载数据大屏、用户管理、角色管理、接口开关、系统提示词、邮箱发信池与公告管理接口。
 */
class AdminConsoleRepository(
    private val transport: AuthorizedHttpTransport,
) {
    suspend fun fetchAnalytics(days: Int = 7, forceRefresh: Boolean = false): AnalyticsOverviewResponse {
        val suffix = if (forceRefresh) "&force_refresh=true" else ""
        return transport.getJson("/console/analytics/overview?days=$days$suffix")
    }

    suspend fun fetchUsers(): List<ConsoleUserItem> =
        transport.getJson("/console/users")

    suspend fun updateUser(request: UpdateUserRequest): ConsoleUserItem =
        transport.postJson("/console/users/update", request)

    suspend fun setUserStatus(userId: Int, status: String): ConsoleUserItem =
        transport.postJson("/console/users/set-status", SetUserStatusRequest(userId = userId, status = status))

    suspend fun revokeUserSessions(userId: Int): RevokeSessionsResponse =
        transport.postJson("/console/users/revoke-sessions", RevokeUserSessionsRequest(userId = userId))

    suspend fun deleteUser(userId: Int): OkResponse =
        transport.postJson("/console/users/delete", DeleteUserRequest(userId = userId))

    suspend fun fetchPermissions(): List<ConsolePermissionItem> =
        transport.getJson("/console/permissions")

    suspend fun fetchRoles(): List<ConsoleRoleItem> =
        transport.getJson("/console/roles")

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

    suspend fun fetchMailAccounts(): List<MailAccountItem> =
        transport.getJson("/console/mail-accounts")

    suspend fun createMailAccount(request: CreateMailAccountRequest): MailAccountItem =
        transport.postJson("/console/mail-accounts/create", request)

    suspend fun updateMailAccount(request: UpdateMailAccountRequest): MailAccountItem =
        transport.postJson("/console/mail-accounts/update", request)

    suspend fun toggleMailAccount(id: String, enabled: Boolean): MailAccountItem =
        transport.postJson("/console/mail-accounts/toggle", ToggleMailAccountRequest(id = id, enabled = enabled))

    suspend fun testMailAccount(id: String, toEmail: String): MailAccountItem =
        transport.postJson("/console/mail-accounts/test", TestMailAccountRequest(id = id, toEmail = toEmail))

    suspend fun deleteMailAccount(id: String): OkResponse =
        transport.postJson("/console/mail-accounts/delete", DeleteMailAccountRequest(id = id))

    suspend fun fetchAnnouncements(): List<AnnouncementItem> =
        transport.getJson("/console/announcements")

    suspend fun fetchActiveAnnouncements(): List<AnnouncementItem> =
        transport.getJson("/announcements/active")

    suspend fun createAnnouncement(request: CreateAnnouncementRequest): AnnouncementItem =
        transport.postJson("/console/announcements/create", request)

    suspend fun updateAnnouncement(request: UpdateAnnouncementRequest): AnnouncementItem =
        transport.postJson("/console/announcements/update", request)

    suspend fun toggleAnnouncement(id: String, published: Boolean): AnnouncementItem =
        transport.postJson("/console/announcements/toggle", ToggleAnnouncementRequest(id = id, published = published))

    suspend fun deleteAnnouncement(id: String): OkResponse =
        transport.postJson("/console/announcements/delete", DeleteAnnouncementRequest(id = id))
}
