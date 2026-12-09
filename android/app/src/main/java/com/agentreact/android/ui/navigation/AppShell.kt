package com.agentreact.android.ui.navigation

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.rounded.ChatBubble
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.ContextCompat
import com.agentreact.android.BuildConfig
import com.agentreact.android.core.network.AgentApiClient
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.ChatThreadItem
import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.PreferencesStore
import com.agentreact.android.core.network.TransportMode
import com.agentreact.android.core.network.VoiceConfiguration
import com.agentreact.android.core.update.AppUpdater
import com.agentreact.android.core.update.UpdateState
import com.agentreact.android.ui.chat.ChatScreen
import com.agentreact.android.ui.knowledge.KnowledgeScreen
import com.agentreact.android.ui.settings.SettingsScreen
import com.agentreact.android.ui.theme.AgentVoiceTheme
import com.agentreact.android.ui.voice.VoiceCallScreen
import com.agentreact.android.voice.SseVoiceTransport
import com.agentreact.android.voice.VoiceCallController
import com.agentreact.android.voice.WebRtcVoiceTransport
import kotlinx.coroutines.launch

private enum class BottomTab(val label: String) {
    CHAT("对话"),
    KNOWLEDGE("知识库"),
    SETTINGS("设置"),
}

@Composable
fun AppShell(prefsStore: PreferencesStore) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val prefs by prefsStore.preferences.collectAsState(initial = AppPreferences())
    val prefsRef = remember { mutableStateOf(prefs) }
    prefsRef.value = prefs

    val apiClient = remember {
        AgentApiClient(
            baseUrlProvider = { prefsRef.value.serverUrl },
            tokenProvider = { prefsRef.value.accessToken },
        )
    }
    val appUpdater = remember { AppUpdater(context.applicationContext) }
    val sseTransport = remember { SseVoiceTransport(apiClient) }
    val webRtcTransport = remember { WebRtcVoiceTransport() }

    var activeTab by remember { mutableStateOf(BottomTab.CHAT) }
    var threads by remember { mutableStateOf<List<ChatThreadItem>>(emptyList()) }
    var selectedThreadId by remember { mutableStateOf<String?>(null) }
    var knowledgeBases by remember { mutableStateOf<List<KnowledgeBaseItem>>(emptyList()) }
    var voiceConfig by remember { mutableStateOf<VoiceConfiguration?>(null) }
    var authStatus by remember { mutableStateOf<String?>(null) }
    var updateState by remember { mutableStateOf<UpdateState>(UpdateState.Idle) }
    var pendingCallThreadId by remember { mutableStateOf<String?>(null) }

    val callController = remember {
        VoiceCallController(
            context = context.applicationContext,
            transportProvider = {
                if (prefsRef.value.transportMode == TransportMode.WEBRTC) webRtcTransport else sseTransport
            },
            prefsProvider = { prefsRef.value },
            ensureThreadId = {
                val created = apiClient.createThread("语音通话")
                threads = listOf(created) + threads
                selectedThreadId = created.threadId
                created.threadId
            },
        )
    }
    val callState by callController.state.collectAsState()

    DisposableEffect(Unit) {
        onDispose { callController.hangUp() }
    }

    fun refreshAll() {
        if (prefsRef.value.accessToken.isBlank()) return
        scope.launch {
            runCatching { apiClient.listThreads() }.onSuccess { list ->
                threads = list
                if (selectedThreadId == null && list.isNotEmpty()) {
                    selectedThreadId = list.first().threadId
                }
            }
            runCatching { apiClient.listKnowledgeBases() }.onSuccess { knowledgeBases = it }
            runCatching { apiClient.fetchVoiceConfig() }.onSuccess { voiceConfig = it }
        }
    }

    LaunchedEffect(prefs.accessToken, prefs.serverUrl) {
        if (prefs.accessToken.isNotBlank()) refreshAll()
    }

    val micPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            callController.startCall(pendingCallThreadId)
        } else {
            authStatus = "请授予麦克风权限以开启实时语音通话"
        }
    }

    fun requestStartVoiceCall(threadId: String?) {
        pendingCallThreadId = threadId
        val granted = ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.RECORD_AUDIO,
        ) == PackageManager.PERMISSION_GRANTED
        if (granted) {
            callController.startCall(threadId)
        } else {
            micPermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
        }
    }

    val activeVoiceLabel = remember(prefs.selectedVoiceId, prefs.selectedVoiceIsSystem, voiceConfig) {
        if (prefs.selectedVoiceIsSystem) {
            voiceConfig?.systemVoices?.find { it.id == prefs.selectedVoiceId }?.label ?: prefs.selectedVoiceId
        } else {
            voiceConfig?.voices?.find { it.id == prefs.selectedVoiceId }?.name ?: prefs.selectedVoiceId
        }
    }

    val transportLabel = if (prefs.transportMode == TransportMode.WEBRTC) "WebRTC" else "HTTP/2 SSE"

    AgentVoiceTheme(
        themeMode = prefs.themeMode,
        dynamicColor = prefs.dynamicColor,
        amoledPureBlack = prefs.amoledPureBlack,
        accentKey = prefs.accentKey,
    ) {
        Box(modifier = Modifier.fillMaxSize()) {
            Scaffold(
                containerColor = MaterialTheme.colorScheme.background,
                bottomBar = {
                    NavigationBar(
                        containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                    ) {
                        NavigationBarItem(
                            selected = activeTab == BottomTab.CHAT,
                            onClick = { activeTab = BottomTab.CHAT },
                            icon = { Icon(Icons.Rounded.ChatBubble, contentDescription = null) },
                            label = { Text(BottomTab.CHAT.label) },
                        )
                        NavigationBarItem(
                            selected = activeTab == BottomTab.KNOWLEDGE,
                            onClick = { activeTab = BottomTab.KNOWLEDGE },
                            icon = { Icon(Icons.AutoMirrored.Rounded.MenuBook, contentDescription = null) },
                            label = { Text(BottomTab.KNOWLEDGE.label) },
                        )
                        NavigationBarItem(
                            selected = activeTab == BottomTab.SETTINGS,
                            onClick = { activeTab = BottomTab.SETTINGS },
                            icon = { Icon(Icons.Rounded.Settings, contentDescription = null) },
                            label = { Text(BottomTab.SETTINGS.label) },
                        )
                    }
                },
            ) { innerPadding ->
                Box(modifier = Modifier.fillMaxSize().padding(innerPadding)) {
                    when (activeTab) {
                        BottomTab.CHAT -> ChatScreen(
                            loggedIn = prefs.accessToken.isNotBlank(),
                            threads = threads,
                            selectedThreadId = selectedThreadId,
                            transportLabel = transportLabel,
                            voiceLabel = activeVoiceLabel,
                            onSelectThread = { selectedThreadId = it },
                            onCreateThread = {
                                scope.launch {
                                    runCatching { apiClient.createThread() }.onSuccess { created ->
                                        threads = listOf(created) + threads
                                        selectedThreadId = created.threadId
                                    }
                                }
                            },
                            onRefresh = ::refreshAll,
                            onStartVoiceCall = ::requestStartVoiceCall,
                        )
                        BottomTab.KNOWLEDGE -> KnowledgeScreen(
                            knowledgeBases = knowledgeBases,
                            mountedKbIds = prefs.mountedKbIds,
                            onToggleKb = { kbId -> scope.launch { prefsStore.toggleKnowledgeBase(kbId) } },
                            onRefresh = ::refreshAll,
                        )
                        BottomTab.SETTINGS -> SettingsScreen(
                            prefs = prefs,
                            voiceConfig = voiceConfig,
                            authStatus = authStatus,
                            updateState = updateState,
                            onSaveServerUrl = { url ->
                                scope.launch {
                                    prefsStore.updateServerUrl(url)
                                    authStatus = "已保存服务端地址"
                                }
                            },
                            onLogin = { serverUrl, identifier, password ->
                                scope.launch {
                                    val cleanedUrl = serverUrl.trim().trimEnd('/')
                                    if (cleanedUrl.isNotBlank() && cleanedUrl != prefsRef.value.serverUrl) {
                                        prefsStore.updateServerUrl(cleanedUrl)
                                        prefsRef.value = prefsRef.value.copy(serverUrl = cleanedUrl)
                                    }
                                    authStatus = "正在登录…"
                                    runCatching {
                                        val tokenResp = apiClient.login(identifier, password)
                                        prefsStore.saveSession(tokenResp.accessToken, identifier)
                                        val me = apiClient.fetchMe()
                                        prefsStore.saveSession(tokenResp.accessToken, me.username)
                                    }.onSuccess {
                                        authStatus = "登录成功"
                                        refreshAll()
                                    }.onFailure { err ->
                                        authStatus = "登录失败：${err.message}"
                                    }
                                }
                            },
                            onLogout = {
                                scope.launch {
                                    callController.hangUp()
                                    prefsStore.clearSession()
                                    threads = emptyList()
                                    knowledgeBases = emptyList()
                                    voiceConfig = null
                                    authStatus = "已退出登录"
                                }
                            },
                            onSelectVoice = { id, isSystem ->
                                scope.launch { prefsStore.updateVoiceSelection(voiceId = id, isSystem = isSystem) }
                            },
                            onSelectSpeed = { spd ->
                                scope.launch { prefsStore.updateVoiceSelection(speed = spd) }
                            },
                            onSelectTransport = { mode ->
                                scope.launch { prefsStore.updateTransportMode(mode) }
                            },
                            onSelectThemeMode = { mode ->
                                scope.launch { prefsStore.updateTheme(mode = mode) }
                            },
                            onToggleDynamicColor = { enabled ->
                                scope.launch { prefsStore.updateTheme(dynamicColor = enabled) }
                            },
                            onToggleAmoledBlack = { enabled ->
                                scope.launch { prefsStore.updateTheme(amoledPureBlack = enabled) }
                            },
                            onCheckUpdate = {
                                scope.launch {
                                    updateState = UpdateState.Checking
                                    appUpdater.checkForUpdate()
                                        .onSuccess { info ->
                                            updateState = if (info == null) {
                                                UpdateState.UpToDate(BuildConfig.VERSION_NAME)
                                            } else {
                                                UpdateState.Available(info)
                                            }
                                        }
                                        .onFailure { err ->
                                            updateState = UpdateState.Error(err.message ?: "检查更新失败")
                                        }
                                }
                            },
                            onDownloadUpdate = { info ->
                                scope.launch {
                                    updateState = UpdateState.Downloading(info, 0f, 0L)
                                    appUpdater.downloadApk(info) { progress, downloaded ->
                                        updateState = UpdateState.Downloading(info, progress, downloaded)
                                    }.onSuccess { apkFile ->
                                        val launched = appUpdater.installApk(apkFile)
                                        updateState = UpdateState.ReadyToInstall(
                                            info = info,
                                            apkFile = apkFile,
                                            needsPermissionHint = !launched,
                                        )
                                    }.onFailure { err ->
                                        updateState = UpdateState.Error(err.message ?: "下载更新失败")
                                    }
                                }
                            },
                            onInstallUpdate = { apkFile ->
                                val current = updateState as? UpdateState.ReadyToInstall
                                val launched = appUpdater.installApk(apkFile)
                                if (current != null) {
                                    updateState = current.copy(needsPermissionHint = !launched)
                                }
                            },
                        )
                    }
                }
            }

            AnimatedVisibility(
                visible = callState.active,
                enter = fadeIn(),
                exit = fadeOut(),
            ) {
                VoiceCallScreen(
                    uiState = callState,
                    voiceLabel = activeVoiceLabel,
                    kbCount = prefs.mountedKbIds.size,
                    onToggleMute = callController::toggleMute,
                    onCycleAudioRoute = callController::cycleAudioRoute,
                    onManualInterrupt = callController::manualInterrupt,
                    onHangUp = {
                        callController.hangUp()
                        refreshAll()
                    },
                )
            }
        }
    }
}
