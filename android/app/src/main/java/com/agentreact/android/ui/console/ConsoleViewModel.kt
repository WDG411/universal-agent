package com.agentreact.android.ui.console

import com.agentreact.android.core.network.AnalyticsOverviewResponse
import com.agentreact.android.core.network.AnnouncementItem
import com.agentreact.android.core.network.ConsoleRoleItem
import com.agentreact.android.core.network.ConsoleUserItem
import com.agentreact.android.core.network.CreateAnnouncementRequest
import com.agentreact.android.core.network.MailAccountItem
import com.agentreact.android.core.network.ManagedApiItem
import com.agentreact.android.core.network.SystemPromptItem
import com.agentreact.android.core.network.UpdateAnnouncementRequest
import com.agentreact.android.data.repository.AdminConsoleRepository
import com.agentreact.android.ui.theme.AsyncActionState
import kotlinx.coroutines.CoroutineScope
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
    MAIL("邮箱管理", "console:mail:read"),
    ANNOUNCEMENTS("公告管理", "console:announcements:read"),
}

enum class AnalyticsSubTab(val label: String) {
    OVERVIEW("指标总览"),
    DAILY("每日明细"),
}

sealed interface ConsoleDialogState {
    data object None : ConsoleDialogState
    data class DeleteUser(val user: ConsoleUserItem) : ConsoleDialogState
    data class DeleteRole(val role: ConsoleRoleItem) : ConsoleDialogState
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
    val apis: List<ManagedApiItem> = emptyList(),
    val prompts: List<SystemPromptItem> = emptyList(),
    val promptDrafts: Map<String, String> = emptyMap(),
    val mailAccounts: List<MailAccountItem> = emptyList(),
    val announcements: List<AnnouncementItem> = emptyList(),
)

/**
 * 系统管理控制台状态管理器：
 * - 统一驱动 7 个管理 Tab 的懒加载、变更操作与类型互斥弹窗状态。
 */
class ConsoleViewModel(
    private val repository: AdminConsoleRepository,
    private val scope: CoroutineScope,
) {
    private val _state = MutableStateFlow(ConsoleUiState())
    val state: StateFlow<ConsoleUiState> = _state.asStateFlow()

    fun openDialog(dialog: ConsoleDialogState) {
        _state.update { it.copy(dialog = dialog) }
    }

    fun dismissDialog() {
        _state.update { it.copy(dialog = ConsoleDialogState.None) }
    }

    fun dismissNotice() {
        _state.update { it.copy(action = it.action.copy(transientNotice = null)) }
    }

    fun dismissError() {
        _state.update { it.copy(action = it.action.copy(errorMessage = null)) }
    }

    fun clearFeedback() {
        _state.update {
            it.copy(action = it.action.copy(transientNotice = null, errorMessage = null))
        }
    }

    fun selectAnalyticsDays(days: Int) {
        _state.update { it.copy(analyticsDays = days) }
    }

    fun selectAnalyticsSubTab(subTab: AnalyticsSubTab) {
        _state.update { it.copy(analyticsSubTab = subTab) }
    }

    fun updatePromptDraft(key: String, value: String) {
        _state.update { current ->
            current.copy(promptDrafts = current.promptDrafts + (key to value))
        }
    }

    fun clearAll() {
        _state.value = ConsoleUiState()
    }

    fun loadTab(tab: ConsoleTab, forceRefresh: Boolean = false) {
        scope.launch {
            _state.update { it.copy(loading = true, action = it.action.copy(errorMessage = null)) }
            runCatching {
                when (tab) {
                    ConsoleTab.ANALYTICS -> {
                        val days = _state.value.analyticsDays
                        val data = repository.fetchAnalytics(days = days, forceRefresh = forceRefresh)
                        _state.update { it.copy(analytics = data) }
                    }
                    ConsoleTab.USERS -> {
                        val list = repository.fetchUsers()
                        _state.update { it.copy(users = list) }
                    }
                    ConsoleTab.ROLES -> {
                        val list = repository.fetchRoles()
                        _state.update { it.copy(roles = list) }
                    }
                    ConsoleTab.APIS -> {
                        val list = repository.fetchApis()
                        _state.update { it.copy(apis = list) }
                    }
                    ConsoleTab.PROMPTS -> {
                        val list = repository.fetchPrompts()
                        _state.update { current ->
                            current.copy(
                                prompts = list,
                                promptDrafts = current.promptDrafts + list.associate { it.key to it.content },
                            )
                        }
                    }
                    ConsoleTab.MAIL -> {
                        val list = repository.fetchMailAccounts()
                        _state.update { it.copy(mailAccounts = list) }
                    }
                    ConsoleTab.ANNOUNCEMENTS -> {
                        val list = repository.fetchAnnouncements()
                        _state.update { it.copy(announcements = list) }
                    }
                }
            }.onFailure { err ->
                _state.update {
                    it.copy(action = it.action.copy(errorMessage = err.message ?: "加载控制台数据失败"))
                }
            }
            _state.update { it.copy(loading = false) }
        }
    }

    fun setUserStatus(userId: Int, active: Boolean) {
        runAction("更新用户状态失败") {
            val updated = repository.setUserStatus(userId, if (active) "active" else "disabled")
            _state.update { cur -> cur.copy(users = cur.users.map { if (it.id == updated.id) updated else it }) }
        }
    }

    fun revokeUserSessions(user: ConsoleUserItem) {
        runAction("注销会话失败") {
            val resp = repository.revokeUserSessions(user.id)
            _state.update { cur ->
                cur.copy(
                    action = cur.action.copy(
                        transientNotice = "已强制下线 ${user.username}（注销 ${resp.revokedSessions} 个会话）",
                    ),
                )
            }
            loadTab(ConsoleTab.USERS)
        }
    }

    fun deleteUser(target: ConsoleUserItem) {
        dismissDialog()
        runAction("删除用户失败") {
            repository.deleteUser(target.id)
            _state.update { cur -> cur.copy(users = cur.users.filterNot { it.id == target.id }) }
        }
    }

    fun deleteRole(target: ConsoleRoleItem) {
        dismissDialog()
        runAction("删除角色失败") {
            repository.deleteRole(target.code)
            _state.update { cur -> cur.copy(roles = cur.roles.filterNot { it.code == target.code }) }
        }
    }

    fun toggleApi(key: String, enabled: Boolean) {
        runAction("切换接口状态失败") {
            val updated = repository.toggleApi(key, enabled)
            _state.update { cur -> cur.copy(apis = cur.apis.map { if (it.key == updated.key) updated else it }) }
        }
    }

    fun updatePrompt(key: String, content: String) {
        runAction("保存提示词失败") {
            val updated = repository.updatePrompt(key, content)
            _state.update { cur ->
                cur.copy(
                    prompts = cur.prompts.map { if (it.key == updated.key) updated else it },
                    promptDrafts = cur.promptDrafts + (updated.key to updated.content),
                )
            }
        }
    }

    fun resetPrompt(key: String) {
        runAction("重置提示词失败") {
            val updated = repository.resetPrompt(key)
            _state.update { cur ->
                cur.copy(
                    prompts = cur.prompts.map { if (it.key == updated.key) updated else it },
                    promptDrafts = cur.promptDrafts + (updated.key to updated.content),
                )
            }
        }
    }

    fun toggleMailAccount(id: String, enabled: Boolean) {
        runAction("切换邮箱状态失败") {
            val updated = repository.toggleMailAccount(id, enabled)
            _state.update { cur ->
                cur.copy(mailAccounts = cur.mailAccounts.map { if (it.id == updated.id) updated else it })
            }
        }
    }

    fun testMailAccount(account: MailAccountItem, toEmail: String) {
        val trimmed = toEmail.trim()
        if (trimmed.isEmpty()) return
        dismissDialog()
        runAction("测试发信失败") {
            val updated = repository.testMailAccount(account.id, trimmed)
            _state.update { cur ->
                cur.copy(
                    mailAccounts = cur.mailAccounts.map { if (it.id == updated.id) updated else it },
                    action = cur.action.copy(transientNotice = "测试邮件已发送至 $trimmed"),
                )
            }
        }
    }

    fun deleteMailAccount(target: MailAccountItem) {
        dismissDialog()
        runAction("删除发信账号失败") {
            repository.deleteMailAccount(target.id)
            _state.update { cur -> cur.copy(mailAccounts = cur.mailAccounts.filterNot { it.id == target.id }) }
        }
    }

    fun toggleAnnouncement(id: String, published: Boolean) {
        runAction("切换公告状态失败") {
            val updated = repository.toggleAnnouncement(id, published)
            _state.update { cur ->
                cur.copy(announcements = cur.announcements.map { if (it.id == updated.id) updated else it })
            }
        }
    }

    fun saveAnnouncement(
        editing: AnnouncementItem?,
        title: String,
        content: String,
        level: String,
        published: Boolean,
    ) {
        val t = title.trim()
        val c = content.trim()
        if (t.isEmpty() || c.isEmpty()) return
        dismissDialog()
        runAction("保存公告失败") {
            val saved = if (editing == null) {
                repository.createAnnouncement(CreateAnnouncementRequest(title = t, content = c, level = level, published = published))
            } else {
                repository.updateAnnouncement(
                    UpdateAnnouncementRequest(id = editing.id, title = t, content = c, level = level, published = published),
                )
            }
            _state.update { cur ->
                cur.copy(
                    announcements = if (editing == null) {
                        listOf(saved) + cur.announcements
                    } else {
                        cur.announcements.map { if (it.id == saved.id) saved else it }
                    },
                )
            }
        }
    }

    fun deleteAnnouncement(target: AnnouncementItem) {
        dismissDialog()
        runAction("删除公告失败") {
            repository.deleteAnnouncement(target.id)
            _state.update { cur ->
                cur.copy(announcements = cur.announcements.filterNot { it.id == target.id })
            }
        }
    }

    private fun runAction(errorFallback: String, block: suspend () -> Unit) {
        scope.launch {
            _state.update { it.copy(action = it.action.copy(busy = true, errorMessage = null)) }
            runCatching { block() }
                .onFailure { err ->
                    _state.update {
                        it.copy(action = it.action.copy(errorMessage = err.message ?: errorFallback))
                    }
                }
            _state.update { it.copy(action = it.action.copy(busy = false)) }
        }
    }
}
