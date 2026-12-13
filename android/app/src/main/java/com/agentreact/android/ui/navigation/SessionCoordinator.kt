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
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.supervisorScope

data class SessionUiState(
    val currentUser: UserInfo? = null,
    val loginLoading: Boolean = false,
    val loginError: String? = null,
    val settingsStatus: String? = null,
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
 * - 统一管理登录、登出（best-effort 调用后端注销接口）、401 全局过期事件（订阅 [AuthorizedHttpTransport.sessionExpiredEvents] SharedFlow，
 *   彻底消灭 AtomicReference 回调槽与两处重复清场逻辑）；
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

    init {
        scope.launch {
            transport.sessionExpiredEvents.collect {
                if (prefsProvider().accessToken.isBlank()) return@collect
                clearSessionInternal(loginError = "登录状态已过期，请重新登录", notifyServerLogout = false)
            }
        }
    }

    fun login(serverUrl: String, username: String, password: String) {
        scope.launch {
            _state.update { it.copy(loginLoading = true, loginError = null) }
            runCatching {
                authRepository.login(serverUrl = serverUrl, username = username, password = password)
            }.onSuccess { session ->
                _state.update {
                    it.copy(
                        currentUser = session.response.user,
                        loginLoading = false,
                        loginError = null,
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

    fun logout() {
        scope.launch {
            clearSessionInternal(loginError = null, notifyServerLogout = true)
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
                    runCatching { knowledgeRepository.listKnowledgeBases() }
                        .onSuccess { list ->
                            _state.update { it.copy(knowledgeBases = list) }
                            runCatching {
                                prefsStore.pruneMountedKnowledgeBases(list.mapTo(HashSet()) { it.kbId })
                            }
                        }
                }
                launch {
                    runCatching { modelConsoleRepository.fetchModelCatalog() }
                        .onSuccess { catalog -> _state.update { it.copy(modelCatalog = catalog) } }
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

    suspend fun ensureVoiceConfigLoaded() {
        if (_state.value.voiceConfig != null) {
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

    private suspend fun clearSessionInternal(loginError: String?, notifyServerLogout: Boolean) {
        onSessionCleared()
        if (notifyServerLogout) {
            authRepository.logout()
        } else {
            authRepository.clearSession()
        }
        _state.value = SessionUiState(loginError = loginError)
    }
}
