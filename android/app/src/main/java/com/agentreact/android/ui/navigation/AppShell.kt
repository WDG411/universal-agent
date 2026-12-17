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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.core.content.ContextCompat
import com.agentreact.android.core.audio.LocalPstnPlayback
import com.agentreact.android.core.network.ThemeMode
import com.agentreact.android.ui.chat.ChatIntent
import com.agentreact.android.ui.theme.AgentVoiceTheme
import com.agentreact.android.ui.theme.AppSnackbarHost
import com.agentreact.android.ui.theme.LocalAppFeedback
import com.agentreact.android.ui.theme.LocalOnToggleTheme
import com.agentreact.android.ui.theme.LocalSemanticColors
import com.agentreact.android.ui.theme.rememberAppFeedbackController
import com.agentreact.android.ui.voice.PstnCallReplaySheet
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
        val appFeedback = rememberAppFeedbackController()
        val pstnPlaybackState by viewModel.pstnRecordingController.playback.collectAsState()
        LaunchedEffect(pstnPlaybackState.error) {
            val err = pstnPlaybackState.error?.trim()
            if (!err.isNullOrEmpty()) {
                appFeedback.showError(err)
                viewModel.pstnRecordingController.clearError()
            }
        }
        LaunchedEffect(callActive, pstnOverlayVisible) {
            if (callActive || pstnOverlayVisible) {
                viewModel.pstnRecordingController.pause()
            }
        }
        CompositionLocalProvider(
            LocalOnToggleTheme provides toggleTheme,
            LocalAppFeedback provides appFeedback,
            LocalPstnPlayback provides viewModel.pstnRecordingController,
        ) {
        if (!isLoggedIn) {
            Box(modifier = Modifier.fillMaxSize()) {
                LoginRoute(
                    viewModel = viewModel,
                    prefs = prefs,
                    onLoginRequested = { activePage = WorkspacePage.CHAT },
                )
                AppSnackbarHost(
                    controller = appFeedback,
                    modifier = Modifier.align(Alignment.BottomCenter),
                )
            }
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

            PstnCallReplaySheet(controller = viewModel.pstnRecordingController)

            AppSnackbarHost(
                controller = appFeedback,
                modifier = Modifier.align(Alignment.BottomCenter),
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
