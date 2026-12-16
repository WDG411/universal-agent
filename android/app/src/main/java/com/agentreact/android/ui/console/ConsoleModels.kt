package com.agentreact.android.ui.console

import com.agentreact.android.core.network.AnalyticsOverviewResponse
import com.agentreact.android.core.network.AnnouncementItem
import com.agentreact.android.core.network.ConsolePermissionItem
import com.agentreact.android.core.network.ConsoleRoleItem
import com.agentreact.android.core.network.ConsoleUserItem
import com.agentreact.android.core.network.CreateAnnouncementRequest
import com.agentreact.android.core.network.CreateMailAccountRequest
import com.agentreact.android.core.network.CreateRoleRequest
import com.agentreact.android.core.network.MailAccountItem
import com.agentreact.android.core.network.ManagedApiItem
import com.agentreact.android.core.network.SystemPromptItem
import com.agentreact.android.core.network.TtsEnginesResponse
import com.agentreact.android.core.network.TtsLiveHealth
import com.agentreact.android.core.network.UpdateAnnouncementRequest
import com.agentreact.android.core.network.UpdateMailAccountRequest
import com.agentreact.android.core.network.UpdateRoleRequest
import com.agentreact.android.core.network.UpdateUserRequest
import com.agentreact.android.data.repository.AdminConsoleRepository
import com.agentreact.android.ui.theme.AsyncActionState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

enum class ConsoleTab(
    val label: String,
    val requiredPermission: String,
) {
    ANALYTICS("数据大屏", "console:analytics:read"),
    USERS("用户管理", "console:users:read"),
    ROLES("角色管理", "console:roles:read"),
    APIS("接口管理", "console:apis:read"),
    PROMPTS("提示词管理", "system:settings:write"),
    TTS("语音引擎", "system:settings:write"),
    MAIL("邮箱管理", "console:mail:read"),
    ANNOUNCEMENTS("公告管理", "console:announcements:read"),
}

enum class AnalyticsSubTab(val label: String) {
    OVERVIEW("指标总览"),
    DAILY("每日明细"),
}

sealed interface ConsoleDialogState {
    data object None : ConsoleDialogState
    data class EditUser(val user: ConsoleUserItem) : ConsoleDialogState
    data class DeleteUser(val user: ConsoleUserItem) : ConsoleDialogState
    data object CreateRole : ConsoleDialogState
    data class EditRole(val role: ConsoleRoleItem) : ConsoleDialogState
    data class DeleteRole(val role: ConsoleRoleItem) : ConsoleDialogState
    data object CreateMail : ConsoleDialogState
    data class EditMail(val account: MailAccountItem) : ConsoleDialogState
    data class TestMail(val account: MailAccountItem) : ConsoleDialogState
    data class DeleteMail(val account: MailAccountItem) : ConsoleDialogState
    data object CreateAnnouncement : ConsoleDialogState
    data class EditAnnouncement(val announcement: AnnouncementItem) : ConsoleDialogState
    data class DeleteAnnouncement(val announcement: AnnouncementItem) : ConsoleDialogState
}

data class ConsoleUiState(
    val loading: Boolean = false,
    val action: AsyncActionState = AsyncActionState(),
    val dialog: ConsoleDialogState = ConsoleDialogState.None,
    val analyticsDays: Int = 7,
    val analyticsSubTab: AnalyticsSubTab = AnalyticsSubTab.OVERVIEW,
    val analytics: AnalyticsOverviewResponse? = null,
    val users: List<ConsoleUserItem> = emptyList(),
    val roles: List<ConsoleRoleItem> = emptyList(),
    val permissions: List<ConsolePermissionItem> = emptyList(),
    val apis: List<ManagedApiItem> = emptyList(),
    val prompts: List<SystemPromptItem> = emptyList(),
    val promptDrafts: Map<String, String> = emptyMap(),
    val mailAccounts: List<MailAccountItem> = emptyList(),
    val announcements: List<AnnouncementItem> = emptyList(),
    val ttsEngines: TtsEnginesResponse? = null,
)

/**
 * 系统管理控制台状态管理器：
 * - 统一驱动 7 个管理 Tab 的懒加载、变更操作与类型互斥弹窗状态。
 */
