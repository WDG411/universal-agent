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
class ConsoleViewModel(
    private val repository: AdminConsoleRepository,
    private val scope: CoroutineScope,
    private val onVoiceConfigChanged: () -> Unit = {},
    private val onKnowledgeFeatureChanged: (Boolean) -> Unit = {},
) {
    companion object {
        private const val TTS_POLL_INTERVAL_MS = 2_500L
        private const val TTS_POLL_MAX_ATTEMPTS = 72
    }

    private val _state = MutableStateFlow(ConsoleUiState())
    val state: StateFlow<ConsoleUiState> = _state.asStateFlow()

    private var activeTab: ConsoleTab? = null
    private var ttsPollJob: Job? = null
    private var lastSettledTtsSignature: String? = null
    private var pendingSwitchTarget: String? = null

    fun openDialog(dialog: ConsoleDialogState) {
        _state.update { it.copy(dialog = dialog) }
        when (dialog) {
            is ConsoleDialogState.EditUser -> ensureRolesLoaded()
            ConsoleDialogState.CreateRole, is ConsoleDialogState.EditRole -> ensurePermissionsLoaded()
            else -> Unit
        }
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

    fun stopTtsPolling() {
        ttsPollJob?.cancel()
        ttsPollJob = null
        activeTab = null
    }

    fun clearAll() {
        stopTtsPolling()
        lastSettledTtsSignature = null
        pendingSwitchTarget = null
        _state.value = ConsoleUiState()
    }

    fun loadTab(tab: ConsoleTab, forceRefresh: Boolean = false) {
        activeTab = tab
        if (tab != ConsoleTab.TTS) {
            ttsPollJob?.cancel()
            ttsPollJob = null
        }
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
                        val perms = runCatching { repository.fetchPermissions() }.getOrDefault(_state.value.permissions)
                        _state.update { it.copy(roles = list, permissions = perms) }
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
                    ConsoleTab.TTS -> {
                        val data = repository.fetchTtsEngines()
                        applyTtsEnginesSnapshot(data)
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

    private fun ensureRolesLoaded() {
        if (_state.value.roles.isNotEmpty()) return
        scope.launch {
            runCatching { repository.fetchRoles() }.onSuccess { list ->
                _state.update { it.copy(roles = list) }
            }
        }
    }

    private fun ensurePermissionsLoaded() {
        if (_state.value.permissions.isNotEmpty()) return
        scope.launch {
            runCatching { repository.fetchPermissions() }.onSuccess { list ->
                _state.update { it.copy(permissions = list) }
            }
        }
    }

    fun updateUser(
        userId: Int,
        username: String,
        email: String,
        roleCode: String,
        status: String,
        password: String?,
    ) {
        val u = username.trim()
        val e = email.trim()
        val r = roleCode.trim()
        val pwd = password?.trim()?.takeIf { it.isNotEmpty() }
        if (u.length < 2 || e.length < 5 || r.length < 2) return
        if (pwd != null && pwd.length < 6) return
        dismissDialog()
        runAction("更新用户信息失败") {
            val updated = repository.updateUser(
                UpdateUserRequest(
                    userId = userId,
                    username = u,
                    email = e,
                    roleCode = r,
                    status = status,
                    password = pwd,
                ),
            )
            _state.update { cur ->
                cur.copy(
                    users = cur.users.map { if (it.id == updated.id) updated else it },
                    action = cur.action.copy(transientNotice = "已保存用户 ${updated.username}"),
                )
            }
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

    fun saveRole(
        editing: ConsoleRoleItem?,
        code: String,
        name: String,
        description: String,
        permissions: List<String>,
    ) {
        val c = (editing?.code ?: code).trim()
        val n = name.trim()
        val d = description.trim()
        if (c.length < 2 || n.isEmpty()) return
        dismissDialog()
        runAction("保存角色失败") {
            val saved = if (editing == null) {
                repository.createRole(
                    CreateRoleRequest(code = c, name = n, description = d, permissions = permissions),
                )
            } else {
                repository.updateRole(
                    UpdateRoleRequest(code = c, name = n, description = d, permissions = permissions),
                )
            }
            _state.update { cur ->
                cur.copy(
                    roles = if (editing == null) {
                        cur.roles + saved
                    } else {
                        cur.roles.map { if (it.code == saved.code) saved else it }
                    },
                    action = cur.action.copy(
                        transientNotice = if (editing == null) "已创建角色 ${saved.name}" else "已更新角色 ${saved.name}",
                    ),
                )
            }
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
            val notice = if (updated.key == "knowledge_entry") {
                if (updated.enabled) {
                    "已开放知识库功能入口，并已启动 Milvus 服务"
                } else {
                    "已关闭知识库功能入口，并已停止 Milvus 服务"
                }
            } else {
                if (updated.enabled) "已开放 ${updated.name}" else "已关闭 ${updated.name}"
            }
            _state.update { cur ->
                cur.copy(
                    apis = cur.apis.map { if (it.key == updated.key) updated else it },
                    action = cur.action.copy(transientNotice = notice),
                )
            }
            if (updated.key == "knowledge_entry") {
                onKnowledgeFeatureChanged(updated.enabled)
            }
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

    fun saveMailAccount(
        editing: MailAccountItem?,
        name: String,
        smtpHost: String,
        smtpPort: Int,
        useTls: Boolean,
        username: String,
        password: String?,
        fromEmail: String,
        fromName: String,
        enabled: Boolean,
        priority: Int,
    ) {
        val n = name.trim()
        val host = smtpHost.trim()
        val user = username.trim()
        val email = fromEmail.trim()
        val sender = fromName.trim().ifEmpty { "Universal Agent" }
        val pwd = password?.trim()?.takeIf { it.isNotEmpty() }
        if (n.isEmpty() || host.isEmpty() || user.isEmpty() || email.length < 5) return
        if (smtpPort !in 1..65535 || priority !in 0..10000) return
        if (editing == null && pwd == null) return
        dismissDialog()
        runAction("保存发信邮箱失败") {
            val saved = if (editing == null) {
                repository.createMailAccount(
                    CreateMailAccountRequest(
                        name = n,
                        smtpHost = host,
                        smtpPort = smtpPort,
                        useTls = useTls,
                        username = user,
                        password = pwd!!,
                        fromEmail = email,
                        fromName = sender,
                        enabled = enabled,
                        priority = priority,
                    ),
                )
            } else {
                repository.updateMailAccount(
                    UpdateMailAccountRequest(
                        id = editing.id,
                        name = n,
                        smtpHost = host,
                        smtpPort = smtpPort,
                        useTls = useTls,
                        username = user,
                        password = pwd,
                        fromEmail = email,
                        fromName = sender,
                        enabled = enabled,
                        priority = priority,
                    ),
                )
            }
            _state.update { cur ->
                cur.copy(
                    mailAccounts = if (editing == null) {
                        listOf(saved) + cur.mailAccounts
                    } else {
                        cur.mailAccounts.map { if (it.id == saved.id) saved else it }
                    },
                    action = cur.action.copy(
                        transientNotice = if (editing == null) "已新增发信邮箱 ${saved.name}" else "已更新发信邮箱 ${saved.name}",
                    ),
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

    fun switchTtsEngine(engine: String) {
        runAction("切换本地语音引擎失败") {
            val res = repository.switchTtsEngine(engine)
            pendingSwitchTarget = engine
            _state.update { cur ->
                val optimistic = (cur.ttsEngines ?: TtsEnginesResponse()).copy(
                    activeEngine = engine,
                    serviceActive = true,
                    live = TtsLiveHealth(
                        status = "loading",
                        loaded = false,
                        engine = null,
                        model = null,
                    ),
                )
                cur.copy(
                    ttsEngines = optimistic,
                    action = cur.action.copy(
                        transientNotice = res.message.ifBlank { "已触发切换至 $engine，正在加载…" },
                    ),
                )
            }
            val refreshed = runCatching { repository.fetchTtsEngines() }.getOrNull()
            if (refreshed != null) {
                applyTtsEnginesSnapshot(refreshed)
            } else {
                ensureTtsPolling()
            }
        }
    }

    fun powerTtsEngine(action: String) {
        val fallback = if (action == "stop") "停止本地语音引擎失败" else "启动本地语音引擎失败"
        runAction(fallback) {
            val res = repository.powerTtsEngine(action)
            if (action == "stop") {
                pendingSwitchTarget = null
                ttsPollJob?.cancel()
                ttsPollJob = null
            } else {
                _state.update { cur ->
                    val optimistic = (cur.ttsEngines ?: TtsEnginesResponse()).copy(
                        serviceActive = true,
                        live = TtsLiveHealth(
                            status = "loading",
                            loaded = false,
                            engine = null,
                            model = null,
                        ),
                    )
                    cur.copy(ttsEngines = optimistic)
                }
            }
            _state.update { cur ->
                cur.copy(
                    action = cur.action.copy(
                        transientNotice = res.message.ifBlank {
                            if (action == "stop") "已停止本地语音引擎" else "已触发启动本地语音引擎"
                        },
                    ),
                )
            }
            val refreshed = runCatching { repository.fetchTtsEngines() }.getOrNull()
            if (refreshed != null) {
                applyTtsEnginesSnapshot(refreshed)
            } else if (action == "start") {
                ensureTtsPolling()
            }
            if (action == "stop") {
                onVoiceConfigChanged()
            }
        }
    }

    private fun isTtsTransitioning(data: TtsEnginesResponse?): Boolean {
        if (data == null) return false
        val stopped = !data.serviceActive || data.live.status == "stopped"
        if (stopped) return false
        return !data.live.loaded || (data.live.engine != null && data.live.engine != data.activeEngine)
    }

    private fun applyTtsEnginesSnapshot(raw: TtsEnginesResponse) {
        val pending = pendingSwitchTarget
        val sanitized = if (pending != null) {
            val targetReady = raw.serviceActive && raw.live.loaded && raw.live.engine == pending
            val failed = !raw.live.error.isNullOrBlank()
            if (targetReady || failed) {
                pendingSwitchTarget = null
                raw
            } else {
                raw.copy(
                    activeEngine = pending,
                    serviceActive = true,
                    live = TtsLiveHealth(
                        status = "loading",
                        loaded = false,
                        engine = null,
                        model = null,
                        sampleRate = raw.live.sampleRate,
                        nativeSampleRate = raw.live.nativeSampleRate,
                        error = raw.live.error,
                    ),
                )
            }
        } else {
            raw
        }

        _state.update { it.copy(ttsEngines = sanitized) }

        val transitioning = isTtsTransitioning(sanitized)
        if (transitioning) {
            ensureTtsPolling()
        } else {
            val sig = "${sanitized.serviceActive}:${sanitized.live.loaded}:${sanitized.live.engine}:${sanitized.activeEngine}"
            if (lastSettledTtsSignature != null && lastSettledTtsSignature != sig) {
                onVoiceConfigChanged()
            }
            lastSettledTtsSignature = sig
            ttsPollJob?.cancel()
            ttsPollJob = null
        }
    }

    private fun ensureTtsPolling() {
        if (activeTab != ConsoleTab.TTS) return
        if (ttsPollJob?.isActive == true) return
        ttsPollJob = scope.launch {
            repeat(TTS_POLL_MAX_ATTEMPTS) {
                delay(TTS_POLL_INTERVAL_MS)
                if (activeTab != ConsoleTab.TTS) return@launch
                val next = runCatching { repository.fetchTtsEngines() }.getOrNull() ?: return@repeat
                applyTtsEnginesSnapshot(next)
                if (!isTtsTransitioning(_state.value.ttsEngines)) {
                    return@launch
                }
            }
            pendingSwitchTarget = null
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
