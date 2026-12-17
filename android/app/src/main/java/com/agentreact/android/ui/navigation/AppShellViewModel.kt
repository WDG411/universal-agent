package com.agentreact.android.ui.navigation

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.ThemeMode
import com.agentreact.android.core.update.AppUpdateCoordinator
import com.agentreact.android.data.repository.VoiceConfigRepository
import com.agentreact.android.di.AppContainer
import com.agentreact.android.ui.chat.ChatIntent
import com.agentreact.android.ui.chat.ChatViewModel
import com.agentreact.android.ui.console.ConsoleViewModel
import com.agentreact.android.ui.knowledge.KnowledgeViewModel
import com.agentreact.android.ui.models.ModelsViewModel
import com.agentreact.android.ui.settings.VoicePreviewController
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

/**
 * 宿主级 ViewModel：
 * - 通过 [AppContainer] 统一装配全部网络、存储、媒体与语音依赖；
 * - 在配置变更期间保活 [SessionCoordinator]、[ChatViewModel]、[AppUpdateCoordinator]、
 *   [VoicePreviewController]、[VoiceCallController] 及各业务模块 ViewModel。
 */
class AppShellViewModel(application: Application) : AndroidViewModel(application) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    val container = AppContainer(application = application, appScope = scope)
    val prefs: StateFlow<AppPreferences> = container.prefs
    val mediaRepository = container.deviceMediaRepository
    val contactsRepository = container.deviceContactsRepository
    val pstnRecordingController = container.pstnRecordingController

    val chatViewModel = ChatViewModel(
        chatRepository = container.chatRepository,
        prefsProvider = { container.livePrefs.get() },
        scope = scope,
        mediaRepository = container.deviceMediaRepository,
        onPersistMountedKbs = { threadId, kbIds ->
            container.updateLivePrefs { cur ->
                val nextMap = if (kbIds.isEmpty()) {
                    cur.mountedKbIdsByThread - threadId
                } else {
                    cur.mountedKbIdsByThread + (threadId to kbIds)
                }
                cur.copy(mountedKbIdsByThread = nextMap)
            }
            scope.launch { container.prefsStore.updateMountedKbsForThread(threadId, kbIds) }
        },
        onClearMountedKbs = {
            container.updateLivePrefs { it.copy(mountedKbIdsByThread = emptyMap()) }
            scope.launch { container.prefsStore.clearMountedKbsByThread() }
        },
    )

    val updateCoordinator = AppUpdateCoordinator(
        appUpdater = container.appUpdater,
        transport = container.httpTransport,
        sseClient = container.sseClient,
        prefsProvider = { container.livePrefs.get() },
        scope = scope,
    )

    val voicePreviewController = VoicePreviewController(
        voiceConfigRepository = container.voiceConfigRepository,
        previewPlayer = container.previewPlayer,
        prefsProvider = { container.livePrefs.get() },
        scope = scope,
    )

    val callController = container.createVoiceCallController(
        ensureThreadId = { chatViewModel.ensureVoiceThread() },
        knowledgeEnabledProvider = { sessionCoordinator.state.value.knowledgeEnabled },
    )

    val pstnCoordinator = container.createPstnCallCoordinator(
        onCallArchived = { threadId ->
            chatViewModel.onIntent(ChatIntent.RefreshThreads)
            if (!threadId.isNullOrBlank()) {
                chatViewModel.onIntent(ChatIntent.SelectThread(threadId))
                pstnRecordingController.ensureCallForThread(threadId, forceRefresh = true)
            } else {
                chatViewModel.onIntent(ChatIntent.ReloadActiveThread)
            }
        },
    )

    val sessionCoordinator: SessionCoordinator = SessionCoordinator(
        transport = container.httpTransport,
        prefsStore = container.prefsStore,
        authRepository = container.authRepository,
        knowledgeRepository = container.knowledgeRepository,
        modelConsoleRepository = container.modelConsoleRepository,
        adminConsoleRepository = container.adminConsoleRepository,
        voiceConfigRepository = container.voiceConfigRepository,
        prefsProvider = { container.livePrefs.get() },
        scope = scope,
        onAfterLoginSuccess = {
            chatViewModel.onIntent(ChatIntent.NewChat)
            chatViewModel.onIntent(ChatIntent.RefreshThreads)
            chatViewModel.startComplianceEventSubscription()
            updateCoordinator.startMonitoring()
        },
        onSessionCleared = {
            voicePreviewController.stop()
            pstnRecordingController.clearSessionCaches()
            callController.hangUp()
            pstnCoordinator.closeSetupSheet(clearDraft = true)
            updateCoordinator.cancelAll()
            chatViewModel.clearAll()
            knowledgeViewModel.clearAll()
            modelsViewModel.clearAll()
            consoleViewModel.clearAll()
        },
    )

    val knowledgeViewModel: KnowledgeViewModel = KnowledgeViewModel(
        knowledgeRepository = container.knowledgeRepository,
        mediaRepository = container.deviceMediaRepository,
        scope = scope,
        onRefreshCatalog = { refreshAll() },
    )

    val modelsViewModel: ModelsViewModel = ModelsViewModel(
        repository = container.modelConsoleRepository,
        scope = scope,
        onCatalogMutated = { refreshAll() },
    )

    val consoleViewModel: ConsoleViewModel = ConsoleViewModel(
        repository = container.adminConsoleRepository,
        scope = scope,
        onVoiceConfigChanged = { sessionCoordinator.refreshVoiceConfig() },
        onKnowledgeFeatureChanged = { enabled ->
            sessionCoordinator.applyKnowledgeFeatureEnabled(enabled)
            if (!enabled) {
                chatViewModel.onIntent(ChatIntent.ClearMountedKnowledgeBases)
                knowledgeViewModel.clearAll()
            }
        },
    )

    fun refreshAll() {
        sessionCoordinator.refreshWorkspaceData()
        chatViewModel.onIntent(ChatIntent.RefreshThreads)
    }

    fun onAuthContextActive() {
        refreshAll()
        chatViewModel.startComplianceEventSubscription()
        updateCoordinator.startMonitoring()
    }

    fun launchVoiceCall(threadId: String?) {
        voicePreviewController.stop()
        scope.launch {
            sessionCoordinator.ensureVoiceConfigLoaded()
            val currentPrefs = container.livePrefs.get()
            if (currentPrefs.accessToken.isBlank()) return@launch
            val unavailableReason = VoiceConfigRepository.validateSelectedVoice(
                config = sessionCoordinator.state.value.voiceConfig,
                current = currentPrefs,
            )
            if (!unavailableReason.isNullOrBlank()) {
                chatViewModel.onIntent(ChatIntent.SetError(unavailableReason))
                return@launch
            }
            callController.startCall(threadId)
        }
    }

    fun hangUpVoiceCall() {
        callController.hangUp()
        chatViewModel.onIntent(ChatIntent.RefreshThreads)
        chatViewModel.onIntent(ChatIntent.ReloadActiveThread)
    }

    // 偏好写入转发（供 UI 轻量调用，避免 Composable 直接操作 DataStore）
    fun updateRoleModel(role: String, modelId: String?) {
        scope.launch {
            val trimmed = modelId?.trim().orEmpty()
            if (trimmed.isEmpty()) {
                container.prefsStore.updateRoleModel(role, null)
                val current = container.livePrefs.get()
                val nextModels = current.selectedModels - role
                callController.onPreferencesChanged(current.copy(selectedModels = nextModels))
                return@launch
            }
            runCatching {
                container.modelConsoleRepository.setDefaultModelRole(role, trimmed)
            }.onSuccess {
                sessionCoordinator.applyRoleBindingLocally(role, trimmed)
                container.prefsStore.updateRoleModel(role, null)
                val current = container.livePrefs.get()
                val nextModels = current.selectedModels - role
                callController.onPreferencesChanged(current.copy(selectedModels = nextModels))
                sessionCoordinator.refreshModelCatalog()
            }.onFailure { err ->
                chatViewModel.onIntent(
                    ChatIntent.SetError("保存模型配置失败：${err.message ?: "请稍后重试"}"),
                )
            }
        }
    }

    fun clearSelectedModels() {
        scope.launch {
            container.prefsStore.clearSelectedModels()
            callController.onPreferencesChanged(container.livePrefs.get().copy(selectedModels = emptyMap()))
        }
    }

    fun dismissAnnouncement(key: String) {
        scope.launch { container.prefsStore.dismissAnnouncement(key) }
    }

    fun updateVoiceSelection(
        asrId: String? = null,
        voiceId: String? = null,
        isSystem: Boolean? = null,
        speed: Float? = null,
    ) {
        scope.launch {
            container.prefsStore.updateVoiceSelection(
                asrId = asrId,
                voiceId = voiceId,
                isSystem = isSystem,
                speed = speed,
            )
            val current = container.livePrefs.get()
            val updated = current.copy(
                selectedAsrId = asrId ?: current.selectedAsrId,
                selectedVoiceId = voiceId ?: current.selectedVoiceId,
                selectedVoiceIsSystem = isSystem ?: current.selectedVoiceIsSystem,
                speechSpeed = speed?.coerceIn(0.8f, 1.4f) ?: current.speechSpeed,
            )
            sessionCoordinator.revalidateVoiceSelection(updated)
            callController.onPreferencesChanged(updated)
        }
    }

    fun updateTheme(
        mode: ThemeMode? = null,
        dynamicColor: Boolean? = null,
        amoledPureBlack: Boolean? = null,
        accentKey: String? = null,
    ) {
        scope.launch {
            container.prefsStore.updateTheme(
                mode = mode,
                dynamicColor = dynamicColor,
                amoledPureBlack = amoledPureBlack,
                accentKey = accentKey,
            )
        }
    }

    fun updateAutoDownloadUpdates(enabled: Boolean) {
        scope.launch { container.prefsStore.updateAutoDownloadUpdates(enabled) }
    }

    override fun onCleared() {
        voicePreviewController.release()
        pstnRecordingController.release()
        updateCoordinator.cancelAll()
        chatViewModel.clearAll()
        callController.release()
        pstnCoordinator.release()
        scope.cancel()
        super.onCleared()
    }
}
