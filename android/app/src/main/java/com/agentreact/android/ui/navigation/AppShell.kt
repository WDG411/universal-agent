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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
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
import com.agentreact.android.ui.voice.VoiceCallScreen
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.launch

/**
 * 顶层路由与导航壳层：
 * - 仅承担权限申请、登录态分流、侧边抽屉路由、页面装配与全屏通话浮层，不包含网络/SSE/业务逻辑。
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
    val sessionState by viewModel.sessionCoordinator.state.collectAsState()
    val chatState by viewModel.chatViewModel.state.collectAsState()
    val updateState by viewModel.updateCoordinator.state.collectAsState()
    val localVoiceState by viewModel.localVoiceModelManager.state.collectAsState()
    val previewState by viewModel.voicePreviewController.state.collectAsState()
    val callState by viewModel.callController.state.collectAsState()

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
        val threadId = chatState.activeThreadId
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

    LaunchedEffect(callState.active) {
        if (callState.active) {
            dismissKeyboard()
        }
    }

    val isLoggedIn = prefs.accessToken.isNotBlank()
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

    BackHandler(enabled = callState.active || drawerState.isOpen || activePage != WorkspacePage.CHAT) {
        when {
            callState.active -> viewModel.hangUpVoiceCall()
            drawerState.isOpen -> scope.launch { drawerState.close() }
            activePage != WorkspacePage.CHAT -> {
                viewModel.voicePreviewController.stop()
                activePage = WorkspacePage.CHAT
            }
        }
    }

    val activeVoiceLabel = remember(prefs.selectedVoiceId, prefs.selectedVoiceIsSystem, sessionState.voiceConfig) {
        if (prefs.selectedVoiceIsSystem) {
            sessionState.voiceConfig?.systemVoices?.find { it.id == prefs.selectedVoiceId }?.label ?: prefs.selectedVoiceId
        } else {
            sessionState.voiceConfig?.voices?.find { it.id == prefs.selectedVoiceId }?.name ?: prefs.selectedVoiceId
        }
    }

    AgentVoiceTheme(
        themeMode = prefs.themeMode,
        dynamicColor = prefs.dynamicColor,
        amoledPureBlack = prefs.amoledPureBlack,
        accentKey = prefs.accentKey,
    ) {
        if (!isLoggedIn) {
            LoginScreen(
                initialServerUrl = prefs.serverUrl,
                initialUsername = prefs.username,
                isLoading = sessionState.loginLoading,
                errorMessage = sessionState.loginError,
                onLogin = { serverUrl, username, password ->
                    activePage = WorkspacePage.CHAT
                    viewModel.sessionCoordinator.login(serverUrl, username, password)
                },
            )
            return@AgentVoiceTheme
        }

        Box(modifier = Modifier.fillMaxSize()) {
            val drawerOpenOrAnimating =
                drawerState.isOpen ||
                    drawerState.targetValue == DrawerValue.Open ||
                    drawerState.isAnimationRunning
            val drawerGesturesEnabled = shouldEnableNavigationDrawerGestures(
                callActive = callState.active,
                activePage = activePage,
                inspectorOpen = isInspectorOpen,
                drawerOpenOrAnimating = drawerOpenOrAnimating,
            )

            ModalNavigationDrawer(
                drawerState = drawerState,
                gesturesEnabled = drawerGesturesEnabled,
                drawerContent = {
                    DrawerContent(
                        username = prefs.username,
                        activePage = activePage,
                        threads = chatState.threads,
                        activeThreadId = chatState.activeThreadId,
                        onSelectPage = { page ->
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
                        onSelectThread = { threadId ->
                            viewModel.voicePreviewController.stop()
                            activePage = WorkspacePage.CHAT
                            viewModel.chatViewModel.onIntent(ChatIntent.SelectThread(threadId))
                            scope.launch { drawerState.close() }
                        },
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
                },
            ) {
                when (activePage) {
                    WorkspacePage.CHAT -> ChatWorkspaceScreen(
                        chatState = chatState,
                        workspace = ChatWorkspaceContext(
                            knowledgeBases = sessionState.knowledgeBases,
                            mountedKbIds = prefs.mountedKbIds,
                            modelCatalog = sessionState.modelCatalog,
                            selectedModels = prefs.selectedModels,
                            announcements = sessionState.announcements,
                            dismissedAnnouncementKeys = prefs.dismissedAnnouncementKeys,
                            voiceLabel = activeVoiceLabel,
                        ),
                        mediaRepository = viewModel.mediaRepository,
                        isInspectorOpen = isInspectorOpen,
                        onInspectorOpenChange = { isInspectorOpen = it },
                        onChatIntent = viewModel.chatViewModel::onIntent,
                        onOpenDrawer = {
                            isInspectorOpen = false
                            dismissKeyboard()
                            scope.launch { drawerState.open() }
                        },
                        onStartVoiceCall = ::requestStartVoiceCall,
                        onToggleKb = viewModel::toggleKnowledgeBase,
                        onSelectRoleModel = viewModel::updateRoleModel,
                        onClearRoleModels = viewModel::clearSelectedModels,
                        onDismissAnnouncement = viewModel::dismissAnnouncement,
                    )

                    WorkspacePage.KNOWLEDGE -> KnowledgeScreen(
                        viewModel = viewModel.knowledgeViewModel,
                        knowledgeBases = sessionState.knowledgeBases,
                        mountedKbIds = prefs.mountedKbIds,
                        onOpenDrawer = {
                            dismissKeyboard()
                            scope.launch { drawerState.open() }
                        },
                        onToggleKb = viewModel::toggleKnowledgeBase,
                    )

                    WorkspacePage.SETTINGS -> SettingsScreen(
                        uiState = SettingsUiState(
                            prefs = prefs,
                            knowledgeBases = sessionState.knowledgeBases,
                            voiceConfig = sessionState.voiceConfig,
                            selectedVoiceUnavailableReason = sessionState.selectedVoiceUnavailableReason,
                            statusMessage = sessionState.settingsStatus,
                            preview = previewState,
                            updateState = updateState,
                            canAccessConsole = sessionState.canAccessConsole,
                            localVoice = localVoiceState,
                        ),
                        actions = SettingsActions(
                            onBack = {
                                viewModel.voicePreviewController.stop()
                                activePage = WorkspacePage.CHAT
                            },
                            onOpenConsole = {
                                viewModel.voicePreviewController.stop()
                                activePage = WorkspacePage.CONSOLE
                            },
                            onToggleKb = viewModel::toggleKnowledgeBase,
                            onRefreshAll = viewModel::refreshAll,
                            onSaveServerUrl = viewModel.sessionCoordinator::saveServerUrl,
                            onLogout = {
                                isInspectorOpen = false
                                scope.launch { drawerState.close() }
                                viewModel.sessionCoordinator.logout()
                            },
                            onSelectAsr = { asrId -> viewModel.updateVoiceSelection(asrId = asrId) },
                            onSelectVoice = { id, isSystem -> viewModel.updateVoiceSelection(voiceId = id, isSystem = isSystem) },
                            onPreviewVoice = viewModel.voicePreviewController::startPreview,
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
                            onSelectVoiceTransportMode = viewModel::updateVoiceTransportMode,
                            onToggleLocalAsr = { enabled -> viewModel.updateLocalVoiceEngine(preferLocalAsr = enabled) },
                            onToggleLocalTts = { enabled -> viewModel.updateLocalVoiceEngine(preferLocalTts = enabled) },
                            onDownloadAsrModel = viewModel.localVoiceModelManager::downloadAsrModel,
                            onDeleteAsrModel = viewModel.localVoiceModelManager::deleteAsrModel,
                            onDownloadVoiceModel = viewModel.localVoiceModelManager::downloadVoiceModel,
                            onDeleteVoiceModel = viewModel.localVoiceModelManager::deleteVoiceModel,
                            onCancelModelDownload = viewModel.localVoiceModelManager::cancelActiveDownload,
                            onClearLocalModels = viewModel.localVoiceModelManager::clearAllModels,
                        ),
                        modelsViewModel = viewModel.modelsViewModel,
                        knowledgeViewModel = viewModel.knowledgeViewModel,
                    )

                    WorkspacePage.CONSOLE -> ConsoleScreen(
                        viewModel = viewModel.consoleViewModel,
                        permissions = sessionState.userPermissions,
                        currentUserId = sessionState.currentUser?.id,
                        onBack = { activePage = WorkspacePage.CHAT },
                    )
                }
            }

            AnimatedVisibility(
                visible = callState.active,
                enter = fadeIn(),
                exit = fadeOut(),
            ) {
                VoiceCallScreen(
                    uiState = callState,
                    amplitudeFlow = viewModel.callController.amplitude,
                    voiceLabel = activeVoiceLabel,
                    voiceConfig = sessionState.voiceConfig,
                    selectedVoiceId = prefs.selectedVoiceId,
                    selectedVoiceIsSystem = prefs.selectedVoiceIsSystem,
                    downloadedVoiceIds = localVoiceState.downloadedVoiceIds,
                    knowledgeBases = sessionState.knowledgeBases,
                    mountedKbIds = prefs.mountedKbIds,
                    onSelectVoice = { voiceId, isSystem ->
                        viewModel.updateVoiceSelection(voiceId = voiceId, isSystem = isSystem)
                    },
                    onToggleKb = viewModel::toggleKnowledgeBase,
                    onClearKbs = viewModel::clearMountedKnowledgeBases,
                    onToggleMute = viewModel.callController::toggleMute,
                    onCycleAudioRoute = { allowBluetooth -> viewModel.callController.cycleAudioRoute(allowBluetooth) },
                    onManualInterrupt = viewModel.callController::manualInterrupt,
                    onHangUp = viewModel::hangUpVoiceCall,
                )
            }
        }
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
