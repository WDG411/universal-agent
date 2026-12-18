package com.agentreact.android.ui.navigation

import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.VoiceConfiguration
import com.agentreact.android.ui.auth.LoginScreen
import com.agentreact.android.ui.chat.ChatIntent
import com.agentreact.android.ui.chat.ChatWorkspaceContext
import com.agentreact.android.ui.chat.ChatWorkspaceScreen
import com.agentreact.android.ui.console.ConsoleScreen
import com.agentreact.android.ui.knowledge.KnowledgeScreen
import com.agentreact.android.ui.settings.SettingsActions
import com.agentreact.android.ui.settings.SettingsScreen
import com.agentreact.android.ui.settings.SettingsUiState
import com.agentreact.android.ui.voice.VoiceCallScreen
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map

/**
 * [AppShell] 各业务页面的路由装配容器：
 * 每个子路由仅收集自身所需的 `StateFlow` 切片，避免单页状态变化触发顶层壳层重组。
 */
@Composable
internal fun LoginRoute(
    viewModel: AppShellViewModel,
    prefs: AppPreferences,
    onLoginRequested: () -> Unit,
) {
    val sessionState by viewModel.sessionCoordinator.state.collectAsState()
    LoginScreen(
        initialUsername = prefs.username,
        isLoading = sessionState.loginLoading,
        errorMessage = sessionState.loginError,
        onLogin = { username, password ->
            onLoginRequested()
            viewModel.sessionCoordinator.login(username, password)
        },
        isSendingCode = sessionState.sendingCode,
        infoMessage = sessionState.loginInfo,
        onSendVerificationCode = { email, onSent ->
            viewModel.sessionCoordinator.sendVerificationCode(email, onSent)
        },
        onRegister = { username, displayName, email, password, verificationCode ->
            onLoginRequested()
            viewModel.sessionCoordinator.register(
                username = username,
                displayName = displayName,
                email = email,
                password = password,
                verificationCode = verificationCode,
            )
        },
        onClearMessages = { viewModel.sessionCoordinator.clearAuthMessages() },
    )
}

@Composable
internal fun DrawerRouteContent(
    viewModel: AppShellViewModel,
    username: String,
    activePage: WorkspacePage,
    knowledgeEnabled: Boolean,
    onCloseDrawer: () -> Unit,
    onSelectPage: (WorkspacePage) -> Unit,
    onNewChat: () -> Unit,
    onOpenPstnCall: () -> Unit,
    onSelectThread: (String) -> Unit,
) {
    val drawerChatSlice by remember(viewModel) {
        viewModel.chatViewModel.state
            .map { it.threads to it.activeThreadId }
            .distinctUntilChanged()
    }.collectAsState(
        initial = viewModel.chatViewModel.state.value.let { it.threads to it.activeThreadId },
    )
    val hasPstnDraft by remember(viewModel) {
        viewModel.pstnCoordinator.state
            .map { it.setupDraft.hasContent || it.pendingProposal != null }
            .distinctUntilChanged()
    }.collectAsState(
        initial = viewModel.pstnCoordinator.state.value.let { it.setupDraft.hasContent || it.pendingProposal != null },
    )
    DrawerContent(
        username = username,
        activePage = activePage,
        knowledgeEnabled = knowledgeEnabled,
        hasPstnDraft = hasPstnDraft,
        threads = drawerChatSlice.first,
        activeThreadId = drawerChatSlice.second,
        onCloseDrawer = onCloseDrawer,
        onSelectPage = onSelectPage,
        onNewChat = onNewChat,
        onOpenPstnCall = onOpenPstnCall,
        onSelectThread = onSelectThread,
        onRenameThread = { threadId, title ->
            viewModel.chatViewModel.onIntent(ChatIntent.RenameThread(threadId, title))
        },
        onPinThread = { threadId, pinned ->
            viewModel.chatViewModel.onIntent(ChatIntent.PinThread(threadId, pinned))
        },
        onDeleteThread = { threadId ->
            viewModel.chatViewModel.onIntent(ChatIntent.DeleteThread(threadId))
        },
    )
}

@Composable
internal fun ChatRoute(
    viewModel: AppShellViewModel,
    prefs: AppPreferences,
    isInspectorOpen: Boolean,
    onInspectorOpenChange: (Boolean) -> Unit,
    onOpenDrawer: () -> Unit,
    onStartVoiceCall: () -> Unit,
    onOpenPstnCall: (contactName: String, phoneNumber: String, objective: String) -> Unit,
) {
    val chatState by viewModel.chatViewModel.state.collectAsState()
    val sessionState by viewModel.sessionCoordinator.state.collectAsState()
    val activeVoiceLabel = rememberActiveVoiceLabel(prefs, sessionState.voiceConfig)

    ChatWorkspaceScreen(
        chatState = chatState,
        diagnosticTurnsFlow = viewModel.chatViewModel.diagnosticTurnsByThread,
        liveStateJsonFlow = viewModel.chatViewModel.liveStateJsonByThread,
        workspace = ChatWorkspaceContext(
            knowledgeEnabled = sessionState.knowledgeEnabled,
            knowledgeBases = if (sessionState.knowledgeEnabled) sessionState.knowledgeBases else emptyList(),
            modelCatalog = sessionState.modelCatalog,
            selectedModels = prefs.selectedModels,
            announcements = sessionState.announcements,
            dismissedAnnouncementKeys = prefs.dismissedAnnouncementKeys,
            voiceLabel = activeVoiceLabel,
        ),
        mediaRepository = viewModel.mediaRepository,
        isInspectorOpen = isInspectorOpen,
        onInspectorOpenChange = onInspectorOpenChange,
        onChatIntent = viewModel.chatViewModel::onIntent,
        onOpenDrawer = onOpenDrawer,
        onStartVoiceCall = onStartVoiceCall,
        onOpenPstnCall = onOpenPstnCall,
        onToggleKb = { kbId -> viewModel.chatViewModel.onIntent(ChatIntent.ToggleKnowledgeBase(kbId)) },
        onSelectRoleModel = viewModel::updateRoleModel,
        onClearRoleModels = viewModel::clearSelectedModels,
        onDismissAnnouncement = viewModel::dismissAnnouncement,
    )
}

@Composable
internal fun KnowledgeRoute(
    viewModel: AppShellViewModel,
    prefs: AppPreferences,
    onOpenDrawer: () -> Unit,
) {
    val sessionState by viewModel.sessionCoordinator.state.collectAsState()
    KnowledgeScreen(
        viewModel = viewModel.knowledgeViewModel,
        knowledgeBases = sessionState.knowledgeBases,
        modelCatalog = sessionState.modelCatalog,
        onOpenDrawer = onOpenDrawer,
    )
}

@Composable
internal fun SettingsRoute(
    viewModel: AppShellViewModel,
    prefs: AppPreferences,
    onBack: () -> Unit,
    onOpenConsole: () -> Unit,
    onLogout: () -> Unit,
) {
    val sessionState by viewModel.sessionCoordinator.state.collectAsState()
    val updateState by viewModel.updateCoordinator.state.collectAsState()
    val previewState by viewModel.voicePreviewController.state.collectAsState()

    SettingsScreen(
        uiState = SettingsUiState(
            prefs = prefs,
            currentUser = sessionState.currentUser,
            profileBusy = sessionState.profileBusy,
            profileError = sessionState.profileError,
            knowledgeEnabled = sessionState.knowledgeEnabled,
            knowledgeBases = sessionState.knowledgeBases,
            modelCatalog = sessionState.modelCatalog,
            voiceConfig = sessionState.voiceConfig,
            selectedVoiceUnavailableReason = sessionState.selectedVoiceUnavailableReason,
            statusMessage = sessionState.settingsStatus,
            preview = previewState,
            updateState = updateState,
            canAccessConsole = sessionState.canAccessConsole,
        ),
        actions = SettingsActions(
            onBack = onBack,
            onOpenConsole = onOpenConsole,
            onRefreshAll = viewModel::refreshAll,
            onEnsureCurrentUserLoaded = { viewModel.sessionCoordinator.ensureCurrentUserLoaded(forceRefresh = false) },
            onRefreshCurrentUser = { viewModel.sessionCoordinator.ensureCurrentUserLoaded(forceRefresh = true) },
            onRefreshVoiceConfig = viewModel.sessionCoordinator::refreshVoiceConfig,
            onUpdateProfile = viewModel.sessionCoordinator::updateProfile,
            onChangePassword = viewModel.sessionCoordinator::changePassword,
            onClearStatusMessage = viewModel.sessionCoordinator::clearSettingsStatus,
            onClearProfileError = viewModel.sessionCoordinator::clearProfileError,
            onLogout = onLogout,
            onSelectVoice = { id, isSystem -> viewModel.updateVoiceSelection(voiceId = id, isSystem = isSystem) },
            onPreviewVoice = { id, isSystem, text -> viewModel.voicePreviewController.startPreview(id, isSystem, text) },
            onStopPreview = viewModel.voicePreviewController::stop,
            onClearPreviewError = viewModel.voicePreviewController::clearError,
            onSelectSpeed = { spd -> viewModel.updateVoiceSelection(speed = spd) },
            onSelectThemeMode = { mode -> viewModel.updateTheme(mode = mode) },
            onToggleDynamicColor = { enabled -> viewModel.updateTheme(dynamicColor = enabled) },
            onToggleAmoledBlack = { enabled -> viewModel.updateTheme(amoledPureBlack = enabled) },
            onSelectAccentKey = { key -> viewModel.updateTheme(accentKey = key) },
            onToggleAutoDownloadUpdates = viewModel::updateAutoDownloadUpdates,
            onCheckUpdate = viewModel.updateCoordinator::checkManually,
            onDownloadUpdate = viewModel.updateCoordinator::downloadAndInstall,
            onInstallUpdate = viewModel.updateCoordinator::installApk,
            onEnrollVoice = { name, refText, fileName, mimeType, bytes, onSuccess, onError ->
                viewModel.sessionCoordinator.enrollVoiceProfile(
                    name = name,
                    refText = refText,
                    fileName = fileName,
                    mimeType = mimeType,
                    bytes = bytes,
                    onSuccess = { createdId ->
                        viewModel.updateVoiceSelection(voiceId = createdId, isSystem = false)
                        onSuccess(createdId)
                    },
                    onError = onError,
                )
            },
            onDeleteVoice = { voiceId, onSuccess, onError ->
                viewModel.sessionCoordinator.deleteVoiceProfile(
                    voiceId = voiceId,
                    onSuccess = onSuccess,
                    onError = onError,
                )
            },
        ),
        modelsViewModel = viewModel.modelsViewModel,
        knowledgeViewModel = viewModel.knowledgeViewModel,
        pstnCoordinator = viewModel.pstnCoordinator,
        contactsRepository = viewModel.contactsRepository,
    )
}

@Composable
internal fun ConsoleRoute(
    viewModel: AppShellViewModel,
    onBack: () -> Unit,
) {
    val sessionState by viewModel.sessionCoordinator.state.collectAsState()
    ConsoleScreen(
        viewModel = viewModel.consoleViewModel,
        permissions = sessionState.userPermissions,
        currentUserId = sessionState.currentUser?.id,
        knowledgeEnabled = sessionState.knowledgeEnabled,
        onBack = onBack,
    )
}

@Composable
internal fun VoiceCallOverlayRoute(
    viewModel: AppShellViewModel,
    prefs: AppPreferences,
) {
    val callState by viewModel.callController.state.collectAsState()
    val sessionState by viewModel.sessionCoordinator.state.collectAsState()
    val activeVoiceLabel = rememberActiveVoiceLabel(prefs, sessionState.voiceConfig)

    VoiceCallScreen(
        uiState = callState,
        amplitudeFlow = viewModel.callController.amplitude,
        voiceLabel = activeVoiceLabel,
        voiceConfig = sessionState.voiceConfig,
        selectedVoiceId = prefs.selectedVoiceId,
        selectedVoiceIsSystem = prefs.selectedVoiceIsSystem,
        onSelectVoice = { voiceId, isSystem ->
            viewModel.updateVoiceSelection(voiceId = voiceId, isSystem = isSystem)
        },
        onRefreshVoiceConfig = viewModel.sessionCoordinator::refreshVoiceConfig,
        onToggleMute = viewModel.callController::toggleMute,
        onCycleAudioRoute = { allowBluetooth -> viewModel.callController.cycleAudioRoute(allowBluetooth) },
        onManualInterrupt = viewModel.callController::manualInterrupt,
        onHangUp = viewModel::hangUpVoiceCall,
    )
}

@Composable
internal fun rememberActiveVoiceLabel(
    prefs: AppPreferences,
    voiceConfig: VoiceConfiguration?,
): String = remember(prefs.selectedVoiceId, prefs.selectedVoiceIsSystem, voiceConfig) {
    if (prefs.selectedVoiceIsSystem) {
        voiceConfig?.systemVoices?.find { it.id == prefs.selectedVoiceId }?.label ?: prefs.selectedVoiceId
    } else {
        voiceConfig?.voices?.find { it.id == prefs.selectedVoiceId }?.name ?: prefs.selectedVoiceId
    }
}
