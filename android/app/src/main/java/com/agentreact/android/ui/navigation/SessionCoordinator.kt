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
    val profileBusy: Boolean = false,
    val profileError: String? = null,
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
    private val pruneSelectedModels: suspend (Map<String, Set<String>>) -> Unit,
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
    constructor(
        transport: AuthorizedHttpTransport,
        prefsStore: PreferencesStore,
        authRepository: AuthRepository,
        knowledgeRepository: KnowledgeRepository,
        modelConsoleRepository: ModelConsoleRepository,
        adminConsoleRepository: AdminConsoleRepository,
        voiceConfigRepository: VoiceConfigRepository,
        prefsProvider: () -> AppPreferences,
        scope: CoroutineScope,
        onAfterLoginSuccess: () -> Unit,
        onSessionCleared: () -> Unit,
    ) : this(
        transport = transport,
        pruneSelectedModels = { valid -> prefsStore.pruneSelectedModels(valid) },
        authRepository = authRepository,
        knowledgeRepository = knowledgeRepository,
        modelConsoleRepository = modelConsoleRepository,
        adminConsoleRepository = adminConsoleRepository,
        voiceConfigRepository = voiceConfigRepository,
        prefsProvider = prefsProvider,
        scope = scope,
        onAfterLoginSuccess = onAfterLoginSuccess,
        onSessionCleared = onSessionCleared,
    )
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

    fun login(username: String, password: String) {
        scope.launch {
            _state.update { it.copy(loginLoading = true, loginError = null, loginInfo = null) }
            runCatching {
                authRepository.login(username = username, password = password)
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

    fun sendVerificationCode(email: String, onSent: () -> Unit = {}) {
        val trimmedEmail = email.trim()
        if (trimmedEmail.isBlank() || !trimmedEmail.contains("@")) {
            _state.update { it.copy(loginError = "请先输入有效的邮箱地址", loginInfo = null) }
            return
        }
        scope.launch {
            _state.update { it.copy(sendingCode = true, loginError = null, loginInfo = null) }
            runCatching {
                authRepository.sendVerificationCode(email = trimmedEmail)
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

    fun ensureCurrentUserLoaded(forceRefresh: Boolean = false) {
        if (!forceRefresh && _state.value.currentUser != null) return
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
                runCatching { pruneSelectedModels(validByRole) }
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

    fun enrollVoiceProfile(
        name: String,
        refText: String,
        fileName: String,
        mimeType: String,
        bytes: ByteArray,
        onSuccess: (createdVoiceId: String) -> Unit = {},
        onError: (String) -> Unit = {},
    ) {
        scope.launch {
            runCatching {
                voiceConfigRepository.enrollVoice(
                    name = name,
                    refText = refText,
                    fileName = fileName,
                    mimeType = mimeType,
                    bytes = bytes,
                )
            }.onSuccess { created ->
                runCatching { voiceConfigRepository.fetchAndReconcileVoiceConfig() }
                    .onSuccess { result ->
                        _state.update {
                            it.copy(
                                voiceConfig = result.config,
                                selectedVoiceUnavailableReason = result.selectedVoiceUnavailableReason,
                                settingsStatus = "已新增克隆音色「${created.name}」",
                            )
                        }
                    }
                onSuccess(created.id)
            }.onFailure { err ->
                onError(err.message ?: "上传克隆音色失败")
            }
        }
    }

    fun deleteVoiceProfile(
        voiceId: String,
        onSuccess: () -> Unit = {},
        onError: (String) -> Unit = {},
    ) {
        scope.launch {
            runCatching { voiceConfigRepository.deleteVoice(voiceId) }
                .onSuccess {
                    runCatching { voiceConfigRepository.fetchAndReconcileVoiceConfig() }
                        .onSuccess { result ->
                            _state.update {
                                it.copy(
                                    voiceConfig = result.config,
                                    selectedVoiceUnavailableReason = result.selectedVoiceUnavailableReason,
                                    settingsStatus = "已删除克隆音色",
                                )
                            }
                        }
                    onSuccess()
                }.onFailure { err ->
                    onError(err.message ?: "删除克隆音色失败")
                }
        }
    }

    fun updateProfile(displayName: String, onSuccess: () -> Unit = {}) {
        val trimmed = displayName.trim()
        if (trimmed.length < 2) {
            _state.update { it.copy(profileError = "用户名长度至少为 2 个字符") }
            return
        }
        scope.launch {
            _state.update { it.copy(profileBusy = true, profileError = null) }
            runCatching { authRepository.updateProfile(trimmed) }
                .onSuccess { updated ->
                    val resolvedName = updated.username.ifBlank { trimmed }
                    _state.update { cur ->
                        val merged = cur.currentUser?.copy(
                            username = resolvedName,
                            displayName = updated.displayName.ifBlank { resolvedName },
                            email = updated.email.ifBlank { cur.currentUser.email },
                        ) ?: updated.copy(username = resolvedName)
                        cur.copy(
                            currentUser = merged,
                            profileBusy = false,
                            profileError = null,
                            settingsStatus = "个人资料已更新",
                        )
                    }
                    onSuccess()
                }
                .onFailure { err ->
                    _state.update {
                        it.copy(
                            profileBusy = false,
                            profileError = formatProfileError(err.message, "更新个人资料失败"),
                        )
                    }
                }
        }
    }

    fun changePassword(oldPassword: String, newPassword: String, onSuccess: () -> Unit = {}) {
        if (oldPassword.isEmpty()) {
            _state.update { it.copy(profileError = "请输入当前登录密码") }
            return
        }
        if (newPassword.length < 8) {
            _state.update { it.copy(profileError = "新密码长度至少为 8 位") }
            return
        }
        scope.launch {
            _state.update { it.copy(profileBusy = true, profileError = null) }
            runCatching { authRepository.changePassword(oldPassword, newPassword) }
                .onSuccess {
                    _state.update { it.copy(profileBusy = false, profileError = null) }
                    onSuccess()
                    clearSessionInternal(
                        loginError = null,
                        notifyServerLogout = false,
                        loginInfo = "密码已修改，请使用新密码重新登录",
                    )
                }
                .onFailure { err ->
                    _state.update {
                        it.copy(
                            profileBusy = false,
                            profileError = formatProfileError(err.message, "修改密码失败"),
                        )
                    }
                }
        }
    }

    fun clearSettingsStatus() {
        _state.update { it.copy(settingsStatus = null) }
    }

    fun clearProfileError() {
        _state.update { it.copy(profileError = null) }
    }

    private fun formatProfileError(rawMessage: String?, fallback: String): String {
        val raw = rawMessage?.trim().orEmpty()
        return when {
            raw.contains("old password mismatch", ignoreCase = true) ||
                raw.contains("INVALID_CREDENTIALS", ignoreCase = true) -> "当前密码不正确，请重新输入"
            raw.contains("WEAK_PASSWORD", ignoreCase = true) -> "新密码长度至少为 8 位"
            raw.contains("already", ignoreCase = true) ||
                raw.contains("duplicate", ignoreCase = true) ||
                raw.contains("USERNAME_TAKEN", ignoreCase = true) -> "该用户名已被占用，请更换后重试"
            raw.isNotEmpty() -> "$fallback：$raw"
            else -> fallback
        }
    }

    private suspend fun clearSessionInternal(
        loginError: String?,
        notifyServerLogout: Boolean,
        loginInfo: String? = null,
    ) {
        fetchMeJob?.cancel()
        fetchMeJob = null
        onSessionCleared()
        if (notifyServerLogout) {
            authRepository.logout()
        } else {
            authRepository.clearSession()
        }
        _state.value = SessionUiState(loginError = loginError, loginInfo = loginInfo)
    }
}
