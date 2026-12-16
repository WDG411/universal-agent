package com.agentreact.android.ui.navigation

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.core.content.ContextCompat
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.ThemeMode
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
import com.agentreact.android.ui.theme.AgentVoiceTheme
import com.agentreact.android.ui.theme.LocalOnToggleTheme
import com.agentreact.android.ui.theme.LocalSemanticColors
import com.agentreact.android.ui.voice.VoiceCallScreen
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

/**
 * 顶层路由与导航壳层：
 * - 仅承担权限申请、登录态分流、侧边抽屉路由、页面装配与全屏通话浮层，不包含网络/SSE/业务逻辑；
 * - 各业务域 `StateFlow` 下推至对应路由容器内局部收集，杜绝单页高频状态变更触发全应用顶层重组。
 */
@Composable
fun AppShell(viewModel: AppShellViewModel) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val focusManager = LocalFocusManager.current
    val keyboardController = LocalSoftwareKeyboardController.current

    fun dismissKeyboard() {
        focusManager.clearFocus(force = true)
        keyboardController?.hide()
    }

    val prefs by viewModel.prefs.collectAsState()
    val callActive by remember(viewModel) {
        viewModel.callController.state.map { it.active }.distinctUntilChanged()
    }.collectAsState(initial = viewModel.callController.state.value.active)
    val pstnOverlayVisible by remember(viewModel) {
        viewModel.pstnCoordinator.state.map { it.isCallOverlayVisible }.distinctUntilChanged()
    }.collectAsState(initial = viewModel.pstnCoordinator.state.value.isCallOverlayVisible)
    val pstnSetupVisible by remember(viewModel) {
        viewModel.pstnCoordinator.state.map { it.showSetupSheet }.distinctUntilChanged()
    }.collectAsState(initial = viewModel.pstnCoordinator.state.value.showSetupSheet)

    val drawerState = rememberDrawerState(initialValue = DrawerValue.Closed)
    var activePage by remember { mutableStateOf(WorkspacePage.CHAT) }
    var isInspectorOpen by remember { mutableStateOf(false) }
    var requestedNotificationPermission by remember { mutableStateOf(false) }
    var pendingCallThreadId by remember { mutableStateOf<String?>(null) }

    val notificationPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { _ -> }

    val micPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            viewModel.chatViewModel.onIntent(ChatIntent.SetError(null))
            viewModel.launchVoiceCall(pendingCallThreadId)
        } else {
            viewModel.chatViewModel.onIntent(ChatIntent.SetError("请授予麦克风权限以开启实时语音通话"))
        }
    }

    fun requestStartVoiceCall() {
        val threadId = viewModel.chatViewModel.state.value.activeThreadId
        pendingCallThreadId = threadId
        val granted = ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.RECORD_AUDIO,
        ) == PackageManager.PERMISSION_GRANTED
        if (granted) {
            viewModel.chatViewModel.onIntent(ChatIntent.SetError(null))
            viewModel.launchVoiceCall(threadId)
        } else {
            micPermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
        }
    }

    LaunchedEffect(drawerState) {
        snapshotFlow {
            drawerState.targetValue == DrawerValue.Open ||
                drawerState.currentValue == DrawerValue.Open ||
                drawerState.isAnimationRunning
        }
            .distinctUntilChanged()
            .filter { it }
            .collect {
                dismissKeyboard()
            }
    }

    LaunchedEffect(activePage) {
        dismissKeyboard()
        if (activePage != WorkspacePage.CHAT) {
            isInspectorOpen = false
        }
    }

    LaunchedEffect(isInspectorOpen) {
        if (isInspectorOpen && drawerState.isOpen) {
            drawerState.close()
        }
    }

    LaunchedEffect(callActive) {
        if (callActive) {
            dismissKeyboard()
        }
    }

    val isLoggedIn = prefs.accessToken.isNotBlank()
    val knowledgeEnabled by remember(viewModel) {
        viewModel.sessionCoordinator.state
            .map { it.knowledgeEnabled }
            .distinctUntilChanged()
    }.collectAsState(initial = viewModel.sessionCoordinator.state.value.knowledgeEnabled)

    LaunchedEffect(knowledgeEnabled) {
        if (!knowledgeEnabled) {
            viewModel.chatViewModel.onIntent(ChatIntent.ClearMountedKnowledgeBases)
            if (activePage == WorkspacePage.KNOWLEDGE) {
                activePage = WorkspacePage.CHAT
            }
        }
    }

    LaunchedEffect(isLoggedIn, prefs.serverUrl, prefs.username) {
        if (isLoggedIn) {
            viewModel.onAuthContextActive()
            if (
                Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                !requestedNotificationPermission &&
                prefs.autoDownloadUpdates
            ) {
                val granted = ContextCompat.checkSelfPermission(
                    context,
                    Manifest.permission.POST_NOTIFICATIONS,
                ) == PackageManager.PERMISSION_GRANTED
                if (!granted) {
                    requestedNotificationPermission = true
                    notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
                }
            }
        }
    }

    val drawerOpenOrAnimating by remember(drawerState) {
        derivedStateOf {
            drawerState.isOpen ||
                drawerState.targetValue == DrawerValue.Open ||
                drawerState.isAnimationRunning
        }
    }

    BackHandler(enabled = callActive || pstnOverlayVisible || drawerState.isOpen || activePage != WorkspacePage.CHAT) {
        when {
            pstnOverlayVisible -> {
                val phase = viewModel.pstnCoordinator.state.value.callPhase
                if (phase == "ended" || phase == "failed") {
                    viewModel.pstnCoordinator.dismissEndedOverlay()
                }
            }
            callActive -> viewModel.hangUpVoiceCall()
            drawerState.isOpen -> scope.launch { drawerState.close() }
            activePage == WorkspacePage.CONSOLE -> {
                activePage = WorkspacePage.SETTINGS
            }
            activePage != WorkspacePage.CHAT -> {
                viewModel.voicePreviewController.stop()
                activePage = WorkspacePage.CHAT
            }
        }
    }

    AgentVoiceTheme(
        themeMode = prefs.themeMode,
        dynamicColor = prefs.dynamicColor,
        amoledPureBlack = prefs.amoledPureBlack,
        accentKey = prefs.accentKey,
    ) {
        val isDarkNow = LocalSemanticColors.current.isDark
        val toggleTheme: () -> Unit = {
            viewModel.updateTheme(mode = if (isDarkNow) ThemeMode.LIGHT else ThemeMode.DARK)
        }
        CompositionLocalProvider(LocalOnToggleTheme provides toggleTheme) {
        if (!isLoggedIn) {
            LoginRoute(
                viewModel = viewModel,
                prefs = prefs,
                onLoginRequested = { activePage = WorkspacePage.CHAT },
            )
            return@CompositionLocalProvider
        }

        Box(modifier = Modifier.fillMaxSize()) {
            val drawerGesturesEnabled = shouldEnableNavigationDrawerGestures(
                callActive = callActive || pstnOverlayVisible,
                activePage = activePage,
                inspectorOpen = isInspectorOpen,
                drawerOpenOrAnimating = drawerOpenOrAnimating,
            )

            ModalNavigationDrawer(
                drawerState = drawerState,
                gesturesEnabled = drawerGesturesEnabled,
                drawerContent = {
                    DrawerRouteContent(
                        viewModel = viewModel,
                        username = prefs.username,
                        activePage = activePage,
                        knowledgeEnabled = knowledgeEnabled,
                        onCloseDrawer = { scope.launch { drawerState.close() } },
                        onSelectPage = { page ->
                            if (page == WorkspacePage.KNOWLEDGE && !knowledgeEnabled) return@DrawerRouteContent
                            if (page != WorkspacePage.SETTINGS) viewModel.voicePreviewController.stop()
                            activePage = page
                            scope.launch { drawerState.close() }
                        },
                        onNewChat = {
                            viewModel.voicePreviewController.stop()
                            activePage = WorkspacePage.CHAT
                            viewModel.chatViewModel.onIntent(ChatIntent.NewChat)
                            scope.launch { drawerState.close() }
                        },
                        onOpenPstnCall = {
                            viewModel.voicePreviewController.stop()
                            dismissKeyboard()
                            scope.launch { drawerState.close() }
                            viewModel.pstnCoordinator.openSetupSheet()
                        },
                        onSelectThread = { threadId ->
                            viewModel.voicePreviewController.stop()
                            activePage = WorkspacePage.CHAT
                            viewModel.chatViewModel.onIntent(ChatIntent.SelectThread(threadId))
                            scope.launch { drawerState.close() }
                        },
                    )
                },
            ) {
                when (activePage) {
                    WorkspacePage.CHAT -> ChatRoute(
                        viewModel = viewModel,
                        prefs = prefs,
                        isInspectorOpen = isInspectorOpen,
                        onInspectorOpenChange = { isInspectorOpen = it },
                        onOpenDrawer = {
                            isInspectorOpen = false
                            dismissKeyboard()
                            scope.launch { drawerState.open() }
                        },
                        onStartVoiceCall = ::requestStartVoiceCall,
                        onOpenPstnCall = { contactName, phoneNumber, objective ->
                            dismissKeyboard()
                            viewModel.pstnCoordinator.openSetupSheet(
                                contactName = contactName,
                                phoneNumber = phoneNumber,
                                objective = objective,
                            )
                        },
                    )

                    WorkspacePage.KNOWLEDGE -> KnowledgeRoute(
                        viewModel = viewModel,
                        prefs = prefs,
                        onOpenDrawer = {
                            dismissKeyboard()
                            scope.launch { drawerState.open() }
                        },
                    )

                    WorkspacePage.SETTINGS -> SettingsRoute(
                        viewModel = viewModel,
                        prefs = prefs,
                        onBack = {
                            viewModel.voicePreviewController.stop()
                            activePage = WorkspacePage.CHAT
                        },
                        onOpenConsole = {
                            viewModel.voicePreviewController.stop()
                            activePage = WorkspacePage.CONSOLE
                        },
                        onLogout = {
                            isInspectorOpen = false
                            scope.launch { drawerState.close() }
                            viewModel.sessionCoordinator.logout()
                        },
                    )

                    WorkspacePage.CONSOLE -> ConsoleRoute(
                        viewModel = viewModel,
                        onBack = { activePage = WorkspacePage.SETTINGS },
                    )
                }
            }

            AnimatedVisibility(
                visible = callActive,
                enter = fadeIn(),
                exit = fadeOut(),
            ) {
                VoiceCallOverlayRoute(
                    viewModel = viewModel,
                    prefs = prefs,
                )
            }

            AnimatedVisibility(
                visible = pstnOverlayVisible,
                enter = fadeIn(),
                exit = fadeOut(),
            ) {
                PstnMonitorOverlayRoute(
                    viewModel = viewModel,
                    prefs = prefs,
                )
            }

            if (pstnSetupVisible) {
                PstnSetupSheetRoute(
                    viewModel = viewModel,
                    prefs = prefs,
                )
            }
        }
        }
    }
}

@Composable
private fun LoginRoute(
    viewModel: AppShellViewModel,
    prefs: AppPreferences,
    onLoginRequested: () -> Unit,
) {
    val sessionState by viewModel.sessionCoordinator.state.collectAsState()
    LoginScreen(
        initialServerUrl = prefs.serverUrl,
        initialUsername = prefs.username,
        isLoading = sessionState.loginLoading,
        errorMessage = sessionState.loginError,
        onLogin = { serverUrl, username, password ->
            onLoginRequested()
            viewModel.sessionCoordinator.login(serverUrl, username, password)
        },
        isSendingCode = sessionState.sendingCode,
        infoMessage = sessionState.loginInfo,
        onSendVerificationCode = { serverUrl, email, onSent ->
            viewModel.sessionCoordinator.sendVerificationCode(serverUrl, email, onSent)
        },
        onRegister = { serverUrl, username, displayName, email, password, verificationCode ->
            onLoginRequested()
            viewModel.sessionCoordinator.register(
                serverUrl = serverUrl,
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
private fun DrawerRouteContent(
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
    DrawerContent(
        username = username,
        activePage = activePage,
        knowledgeEnabled = knowledgeEnabled,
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
private fun ChatRoute(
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
private fun KnowledgeRoute(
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
private fun SettingsRoute(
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
            onEnsureCurrentUserLoaded = viewModel.sessionCoordinator::ensureCurrentUserLoaded,
            onRefreshVoiceConfig = viewModel.sessionCoordinator::refreshVoiceConfig,
            onSaveServerUrl = viewModel.sessionCoordinator::saveServerUrl,
            onLogout = onLogout,
            onSelectVoice = { id, isSystem -> viewModel.updateVoiceSelection(voiceId = id, isSystem = isSystem) },
            onPreviewVoice = { id, isSystem, text -> viewModel.voicePreviewController.startPreview(id, isSystem, text) },
            onStopPreview = viewModel.voicePreviewController::stop,
            onSelectSpeed = { spd -> viewModel.updateVoiceSelection(speed = spd) },
            onSelectThemeMode = { mode -> viewModel.updateTheme(mode = mode) },
            onToggleDynamicColor = { enabled -> viewModel.updateTheme(dynamicColor = enabled) },
            onToggleAmoledBlack = { enabled -> viewModel.updateTheme(amoledPureBlack = enabled) },
            onSelectAccentKey = { key -> viewModel.updateTheme(accentKey = key) },
            onToggleAutoDownloadUpdates = viewModel::updateAutoDownloadUpdates,
            onCheckUpdate = viewModel.updateCoordinator::checkManually,
            onDownloadUpdate = viewModel.updateCoordinator::downloadAndInstall,
            onInstallUpdate = viewModel.updateCoordinator::installApk,
        ),
        modelsViewModel = viewModel.modelsViewModel,
        knowledgeViewModel = viewModel.knowledgeViewModel,
        pstnCoordinator = viewModel.pstnCoordinator,
        contactsRepository = viewModel.contactsRepository,
    )
}

@Composable
private fun ConsoleRoute(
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
private fun VoiceCallOverlayRoute(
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

/**
 * 统一判定左侧会话列表抽屉（ModalNavigationDrawer）是否允许滑动手势：
 * - 通话浮层激活时一律禁用；
 * - 左侧抽屉已打开或正处于开关动画中时保持启用，确保可正常向左滑关闭；
 * - 左侧抽屉关闭状态下：CHAT 页仅在右侧检查器/内置浏览器关闭时允许右滑打开；
 *   KNOWLEDGE 页保留顶层抽屉右滑打开；SETTINGS / CONSOLE 等二级页禁用右滑打开。
 */
internal fun shouldEnableNavigationDrawerGestures(
    callActive: Boolean,
    activePage: WorkspacePage,
    inspectorOpen: Boolean,
    drawerOpenOrAnimating: Boolean,
): Boolean {
    if (callActive) return false
    if (drawerOpenOrAnimating) return true
    return when (activePage) {
        WorkspacePage.CHAT -> !inspectorOpen
        WorkspacePage.KNOWLEDGE -> true
        WorkspacePage.SETTINGS, WorkspacePage.CONSOLE -> false
    }
}
