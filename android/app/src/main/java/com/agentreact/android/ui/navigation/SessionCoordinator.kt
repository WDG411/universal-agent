package com.agentreact.android.ui.navigation

import com.agentreact.android.core.network.AnnouncementItem
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.AuthorizedHttpTransport
import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.ModelMetaResponse
import com.agentreact.android.core.network.PreferencesStore
import com.agentreact.android.core.network.UserInfo
import com.agentreact.android.core.network.VoiceConfiguration
import com.agentreact.android.data.repository.AdminConsoleRepository
import com.agentreact.android.data.repository.AuthRepository
import com.agentreact.android.data.repository.KnowledgeRepository
import com.agentreact.android.data.repository.ModelConsoleRepository
import com.agentreact.android.data.repository.VoiceConfigRepository
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.supervisorScope

data class SessionUiState(
    val currentUser: UserInfo? = null,
    val loginLoading: Boolean = false,
    val sendingCode: Boolean = false,
    val loginError: String? = null,
    val loginInfo: String? = null,
    val settingsStatus: String? = null,
    val knowledgeEnabled: Boolean = true,
    val knowledgeBases: List<KnowledgeBaseItem> = emptyList(),
    val modelCatalog: ModelMetaResponse? = null,
    val announcements: List<AnnouncementItem> = emptyList(),
    val voiceConfig: VoiceConfiguration? = null,
    val selectedVoiceUnavailableReason: String? = null,
) {
    val userPermissions: Set<String>
        get() = currentUser?.permissions.orEmpty().toSet()

    val canAccessConsole: Boolean
        get() = "console:access" in userPermissions || currentUser?.isAdmin == true
}

/**
 * 全局会话与工作台元数据协调器：
 * - 统一管理登录、注册、邮箱验证码发送、登出（best-effort 调用后端注销接口）、401 全局过期事件；
 * - 使用 `supervisorScope` 并发刷新当前用户、知识库列表、模型目录、活跃公告与语音配置，降低冷启动耗时。
 */
class SessionCoordinator(
    private val transport: AuthorizedHttpTransport,
    private val prefsStore: PreferencesStore,
    private val authRepository: AuthRepository,
    private val knowledgeRepository: KnowledgeRepository,
    private val modelConsoleRepository: ModelConsoleRepository,
    private val adminConsoleRepository: AdminConsoleRepository,
    private val voiceConfigRepository: VoiceConfigRepository,
    private val prefsProvider: () -> AppPreferences,
    private val scope: CoroutineScope,
    private val onAfterLoginSuccess: () -> Unit,
    private val onSessionCleared: () -> Unit,
) {
    private val _state = MutableStateFlow(SessionUiState())
    val state: StateFlow<SessionUiState> = _state.asStateFlow()

    private var fetchMeJob: Job? = null

    init {
        scope.launch {
            transport.sessionExpiredEvents.collect {
                if (prefsProvider().accessToken.isBlank()) return@collect
                clearSessionInternal(loginError = "登录状态已过期，请重新登录", notifyServerLogout = false)
            }
        }
    }

    fun clearAuthMessages() {
        _state.update { it.copy(loginError = null, loginInfo = null) }
    }

    fun login(serverUrl: String, username: String, password: String) {
        scope.launch {
            _state.update { it.copy(loginLoading = true, loginError = null, loginInfo = null) }
            runCatching {
                authRepository.login(serverUrl = serverUrl, username = username, password = password)
            }.onSuccess { session ->
                _state.update {
                    it.copy(
                        currentUser = session.response.user,
                        loginLoading = false,
                        loginError = null,
                        loginInfo = null,
                    )
                }
                onAfterLoginSuccess()
                refreshWorkspaceData()
            }.onFailure { err ->
                _state.update {
                    it.copy(
                        loginLoading = false,
                        loginError = "登录失败：${err.message}",
                    )
                }
            }
        }
    }

    fun sendVerificationCode(serverUrl: String, email: String, onSent: () -> Unit = {}) {
        val trimmedEmail = email.trim()
        if (trimmedEmail.isBlank() || !trimmedEmail.contains("@")) {
            _state.update { it.copy(loginError = "请先输入有效的邮箱地址", loginInfo = null) }
            return
        }
        scope.launch {
            _state.update { it.copy(sendingCode = true, loginError = null, loginInfo = null) }
            runCatching {
                authRepository.sendVerificationCode(serverUrl = serverUrl, email = trimmedEmail)
            }.onSuccess { resp ->
                val minutes = (resp.expiresIn / 60).coerceAtLeast(1)
                _state.update {
                    it.copy(
                        sendingCode = false,
                        loginError = null,
                        loginInfo = "验证码已发送至邮箱，$minutes 分钟内有效",
                    )
                }
                onSent()
            }.onFailure { err ->
                _state.update {
                    it.copy(
                        sendingCode = false,
                        loginError = "发送验证码失败：${err.message}",
                    )
                }
            }
        }
    }

    fun register(
        serverUrl: String,
        username: String,
        displayName: String,
        email: String,
        password: String,
        verificationCode: String,
    ) {
        scope.launch {
            _state.update { it.copy(loginLoading = true, loginError = null, loginInfo = null) }
            runCatching {
                authRepository.register(
                    serverUrl = serverUrl,
                    username = username,
                    displayName = displayName,
                    email = email,
                    password = password,
                    verificationCode = verificationCode,
                )
            }.onSuccess { session ->
                if (session.response.accessToken.isNotBlank()) {
                    _state.update {
                        it.copy(
                            currentUser = session.response.user,
                            loginLoading = false,
                            loginError = null,
                            loginInfo = null,
                        )
                    }
                    onAfterLoginSuccess()
                    refreshWorkspaceData()
                } else {
                    _state.update {
                        it.copy(
                            loginLoading = false,
                            loginError = null,
                            loginInfo = "注册成功，请使用新账号登录",
                        )
                    }
                }
            }.onFailure { err ->
                _state.update {
                    it.copy(
                        loginLoading = false,
                        loginError = "注册失败：${err.message}",
                    )
                }
            }
        }
    }

    fun logout() {
        scope.launch {
            clearSessionInternal(loginError = null, notifyServerLogout = true)
        }
    }

    fun ensureCurrentUserLoaded() {
        if (_state.value.currentUser != null) return
        if (prefsProvider().accessToken.isBlank()) return
        if (fetchMeJob?.isActive == true) return
        fetchMeJob = scope.launch {
            runCatching { authRepository.fetchMe() }
                .onSuccess { user -> _state.update { it.copy(currentUser = user) } }
        }
    }

    fun refreshWorkspaceData() {
        if (prefsProvider().accessToken.isBlank()) return
        scope.launch {
            supervisorScope {
                launch {
                    runCatching { authRepository.fetchMe() }
                        .onSuccess { user -> _state.update { it.copy(currentUser = user) } }
                }
                launch {
                    refreshKnowledgeDataInternal()
                }
                launch {
                    refreshModelCatalogInternal()
                }
                launch {
                    runCatching { adminConsoleRepository.fetchActiveAnnouncements() }
                        .onSuccess { list -> _state.update { it.copy(announcements = list) } }
                }
                launch {
                    runCatching { voiceConfigRepository.fetchAndReconcileVoiceConfig() }
                        .onSuccess { result ->
                            _state.update {
                                it.copy(
                                    voiceConfig = result.config,
                                    selectedVoiceUnavailableReason = result.selectedVoiceUnavailableReason,
                                )
                            }
                        }
                }
            }
        }
    }

    fun applyKnowledgeFeatureEnabled(enabled: Boolean) {
        _state.update {
            it.copy(
                knowledgeEnabled = enabled,
                knowledgeBases = if (enabled) it.knowledgeBases else emptyList(),
            )
        }
        if (enabled && prefsProvider().accessToken.isNotBlank()) {
            scope.launch {
                refreshKnowledgeDataInternal()
            }
        }
    }

    private suspend fun refreshKnowledgeDataInternal() {
        val enabled = runCatching { knowledgeRepository.fetchKnowledgeStatus().enabled }
            .getOrDefault(true)
        if (!enabled) {
            _state.update { it.copy(knowledgeEnabled = false, knowledgeBases = emptyList()) }
            return
        }
        _state.update { it.copy(knowledgeEnabled = true) }
        runCatching { knowledgeRepository.listKnowledgeBases() }
            .onSuccess { list ->
                _state.update { it.copy(knowledgeBases = list) }
            }
    }

    fun refreshModelCatalog() {
        if (prefsProvider().accessToken.isBlank()) return
        scope.launch {
            refreshModelCatalogInternal()
        }
    }

    fun applyRoleBindingLocally(role: String, modelId: String) {
        _state.update { cur ->
            val catalog = cur.modelCatalog ?: return@update cur
            val updatedRoles = catalog.roles.toMutableMap().apply { put(role, modelId) }
            val updatedOptions = catalog.roleOptions.map { opt ->
                if (opt.role == role) opt.copy(defaultModel = modelId) else opt
            }
            cur.copy(
                modelCatalog = catalog.copy(
                    roles = updatedRoles,
                    roleOptions = updatedOptions,
                ),
            )
        }
    }

    private suspend fun refreshModelCatalogInternal() {
        runCatching { modelConsoleRepository.fetchModelCatalog() }
            .onSuccess { catalog ->
                _state.update { it.copy(modelCatalog = catalog) }
                val validByRole = catalog.roleOptions.associate { it.role to it.models.toSet() }
                runCatching { prefsStore.pruneSelectedModels(validByRole) }
            }
    }

    fun refreshVoiceConfig() {
        if (prefsProvider().accessToken.isBlank()) return
        scope.launch {
            ensureVoiceConfigLoaded(forceRefresh = true)
        }
    }

    suspend fun ensureVoiceConfigLoaded(forceRefresh: Boolean = false) {
        if (!forceRefresh && _state.value.voiceConfig != null) {
            revalidateVoiceSelection(prefsProvider())
            return
        }
        runCatching { voiceConfigRepository.fetchAndReconcileVoiceConfig() }
            .onSuccess { result ->
                _state.update {
                    it.copy(
                        voiceConfig = result.config,
                        selectedVoiceUnavailableReason = result.selectedVoiceUnavailableReason,
                    )
                }
            }
    }

    fun revalidateVoiceSelection(prefs: AppPreferences) {
        _state.update { cur ->
            cur.copy(
                selectedVoiceUnavailableReason = VoiceConfigRepository.validateSelectedVoice(
                    config = cur.voiceConfig,
                    current = prefs,
                ),
            )
        }
    }

    fun saveServerUrl(url: String) {
        scope.launch {
            prefsStore.updateServerUrl(url)
            _state.update { it.copy(settingsStatus = "已保存服务端地址") }
        }
    }

    fun clearSettingsStatus() {
        _state.update { it.copy(settingsStatus = null) }
    }

    private suspend fun clearSessionInternal(loginError: String?, notifyServerLogout: Boolean) {
        fetchMeJob?.cancel()
        fetchMeJob = null
        onSessionCleared()
        if (notifyServerLogout) {
            authRepository.logout()
        } else {
            authRepository.clearSession()
        }
        _state.value = SessionUiState(loginError = loginError)
    }
}
