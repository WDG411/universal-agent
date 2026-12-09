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
import com.agentreact.android.core.audio.VoicePreviewPlayer
import com.agentreact.android.core.network.AgentApiClient
import com.agentreact.android.core.network.AnnouncementItem
import com.agentreact.android.core.network.AppPreferences
import com.agentreact.android.core.network.ChatResumeRequest
import com.agentreact.android.core.network.ChatSseEvent
import com.agentreact.android.core.network.ChatStreamRequest
import com.agentreact.android.core.network.ChatThreadItem
import com.agentreact.android.core.network.ComplianceViolationItem
import com.agentreact.android.core.network.InterruptPayload
import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.ModelMetaResponse
import com.agentreact.android.core.network.PreferencesStore
import com.agentreact.android.core.network.ProgressItem
import com.agentreact.android.core.network.ResumeDecisionPayload
import com.agentreact.android.core.network.ThreadMessageItem
import com.agentreact.android.core.network.ToolCallItem
import com.agentreact.android.core.network.VoiceConfiguration
import com.agentreact.android.core.update.AppUpdater
import com.agentreact.android.core.update.UpdateInfo
import com.agentreact.android.core.update.UpdateState
import com.agentreact.android.ui.auth.LoginScreen
import com.agentreact.android.ui.chat.ChatWorkspaceScreen
import com.agentreact.android.ui.knowledge.KnowledgeScreen
import com.agentreact.android.ui.settings.SettingsScreen
import com.agentreact.android.ui.theme.AgentVoiceTheme
import com.agentreact.android.ui.voice.VoiceCallScreen
import com.agentreact.android.voice.VoiceCallController
import com.agentreact.android.voice.WsVoiceTransport
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import okhttp3.Call
import java.util.UUID
import java.util.concurrent.atomic.AtomicReference

@Composable
fun AppShell(prefsStore: PreferencesStore) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val prefs by prefsStore.preferences.collectAsState(initial = AppPreferences())
    val livePrefs = remember { AtomicReference(prefs) }
    livePrefs.set(prefs)

    val appUpdater = remember { AppUpdater(context.applicationContext) }
    val previewPlayer = remember { VoicePreviewPlayer(context.applicationContext) }
    val drawerState = rememberDrawerState(initialValue = DrawerValue.Closed)
    var activePage by remember { mutableStateOf(WorkspacePage.CHAT) }

    // Auth & global states
    var loginLoading by remember { mutableStateOf(false) }
    var loginError by remember { mutableStateOf<String?>(null) }
    var settingsStatus by remember { mutableStateOf<String?>(null) }
    var updateState by remember { mutableStateOf<UpdateState>(UpdateState.Idle) }
    var handledAutoUpdateBuild by remember { mutableStateOf(0) }
    var downloadUpdateJob by remember { mutableStateOf<Job?>(null) }
    var requestedNotificationPermission by remember { mutableStateOf(false) }

    // Voice preview states
    var previewJob by remember { mutableStateOf<Job?>(null) }
    var previewLoadingVoiceId by remember { mutableStateOf<String?>(null) }
    var previewPlayingVoiceId by remember { mutableStateOf<String?>(null) }
    var previewError by remember { mutableStateOf<String?>(null) }

    // Threads & current chat states
    var threads by remember { mutableStateOf<List<ChatThreadItem>>(emptyList()) }
    var activeThreadId by remember { mutableStateOf<String?>(null) }
    var messages by remember { mutableStateOf<List<ThreadMessageItem>>(emptyList()) }
    var isLoadingMessages by remember { mutableStateOf(false) }
    var isStreaming by remember { mutableStateOf(false) }
    var streamError by remember { mutableStateOf<String?>(null) }
    var pendingInterrupt by remember { mutableStateOf<InterruptPayload?>(null) }
    var activeChatCall by remember { mutableStateOf<Call?>(null) }

    // Knowledge, Models, Announcements & Voice states
    var knowledgeBases by remember { mutableStateOf<List<KnowledgeBaseItem>>(emptyList()) }
    var modelCatalog by remember { mutableStateOf<ModelMetaResponse?>(null) }
    var announcements by remember { mutableStateOf<List<AnnouncementItem>>(emptyList()) }
    var voiceConfig by remember { mutableStateOf<VoiceConfiguration?>(null) }
    var pendingCallThreadId by remember { mutableStateOf<String?>(null) }

    val sessionExpiredHandlerRef = remember { AtomicReference<() -> Unit>({}) }

    val apiClient = remember {
        AgentApiClient(
            baseUrlProvider = { livePrefs.get().serverUrl },
            tokenProvider = { livePrefs.get().accessToken },
            refreshTokenProvider = { livePrefs.get().refreshToken },
            onTokensRefreshed = { newAccess, newRefresh ->
                livePrefs.updateAndGet { current ->
                    current.copy(
                        accessToken = newAccess,
                        refreshToken = newRefresh.ifBlank { current.refreshToken },
                    )
                }
                scope.launch {
                    prefsStore.updateTokens(newAccess, newRefresh)
                }
            },
            onSessionExpired = {
                sessionExpiredHandlerRef.get().invoke()
            },
        )
    }
    val wsTransport = remember { WsVoiceTransport(apiClient) }

    val callController = remember {
        VoiceCallController(
            context = context.applicationContext,
            wsTransport = wsTransport,
            prefsProvider = { livePrefs.get() },
            ensureThreadId = {
                val created = apiClient.createThread("语音通话")
                threads = listOf(created) + threads
                activeThreadId = created.threadId
                created.threadId
            },
        )
    }
    val callState by callController.state.collectAsState()

    val notificationPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { _ ->
        // 无论是否授予通知权限，均不影响自动下载与直接拉起系统安装器
    }

    fun triggerDownloadAndInstall(info: UpdateInfo) {
        if (updateState is UpdateState.Downloading) return
        downloadUpdateJob?.cancel()
        downloadUpdateJob = scope.launch {
            updateState = UpdateState.Downloading(info, 0f, 0L)
            appUpdater.downloadApk(info) { progress, downloaded ->
                updateState = UpdateState.Downloading(info, progress, downloaded)
            }.onSuccess { apkFile ->
                appUpdater.showUpdateReadyNotification(info, apkFile)
                val launched = appUpdater.installApk(apkFile)
                updateState = UpdateState.ReadyToInstall(
                    info = info,
                    apkFile = apkFile,
                    needsPermissionHint = !launched,
                )
            }.onFailure { err ->
                if (err !is CancellationException) {
                    updateState = UpdateState.Error(err.message ?: "下载更新失败")
                }
            }
        }
    }

    fun handleIncomingRelease(info: UpdateInfo) {
        if (info.buildNumber <= BuildConfig.VERSION_CODE) return
        if (info.buildNumber <= handledAutoUpdateBuild) return
        handledAutoUpdateBuild = info.buildNumber
        if (updateState !is UpdateState.Downloading) {
            updateState = UpdateState.Available(info)
        }
        if (livePrefs.get().autoDownloadUpdates) {
            triggerDownloadAndInstall(info)
        }
    }

    fun stopVoicePreview() {
        previewJob?.cancel()
        previewJob = null
        previewPlayer.stop()
        previewLoadingVoiceId = null
        previewPlayingVoiceId = null
    }

    sessionExpiredHandlerRef.set {
        scope.launch(Dispatchers.Main) {
            if (livePrefs.get().accessToken.isBlank()) return@launch
            activeChatCall?.cancel()
            activeChatCall = null
            isStreaming = false
            stopVoicePreview()
            callController.hangUp()
            livePrefs.updateAndGet { it.copy(accessToken = "", refreshToken = "") }
            prefsStore.clearSession()
            threads = emptyList()
            activeThreadId = null
            messages = emptyList()
            knowledgeBases = emptyList()
            modelCatalog = null
            announcements = emptyList()
            voiceConfig = null
            pendingInterrupt = null
            streamError = null
            loginError = "登录状态已过期，请重新登录"
        }
    }

    fun startVoicePreview(voiceId: String, isSystem: Boolean) {
        stopVoicePreview()
        previewError = null
        previewLoadingVoiceId = voiceId
        previewJob = scope.launch {
            runCatching {
                apiClient.fetchVoicePreview(
                    voiceId = if (isSystem) null else voiceId,
                    systemModelId = if (isSystem) voiceId else null,
                    speed = livePrefs.get().speechSpeed,
                )
            }.onSuccess { (bytes, mediaType) ->
                previewLoadingVoiceId = null
                previewPlayingVoiceId = voiceId
                previewPlayer.play(
                    bytes = bytes,
                    mediaType = mediaType,
                    onFinished = {
                        scope.launch(Dispatchers.Main) {
                            if (previewPlayingVoiceId == voiceId) {
                                previewPlayingVoiceId = null
                            }
                        }
                    },
                    onError = { msg ->
                        scope.launch(Dispatchers.Main) {
                            previewPlayingVoiceId = null
                            previewError = msg
                        }
                    },
                )
            }.onFailure { err ->
                if (err !is CancellationException) {
                    previewLoadingVoiceId = null
                    previewPlayingVoiceId = null
                    previewError = "试听失败：${err.message}"
                }
            }
        }
    }

    DisposableEffect(Unit) {
        onDispose {
            activeChatCall?.cancel()
            downloadUpdateJob?.cancel()
            previewJob?.cancel()
            previewPlayer.release()
            callController.hangUp()
        }
    }

    suspend fun reconcileVoiceConfig(config: VoiceConfiguration) {
        voiceConfig = config
        val current = livePrefs.get()

        val validAsrIds = config.asrModels.map { it.id }
        val nextAsr = if (validAsrIds.isNotEmpty() && current.selectedAsrId !in validAsrIds) {
            validAsrIds.first()
        } else {
            null
        }

        val readyCustomIds = config.voices.filter { it.status == "ready" }.map { it.id }
        val systemVoiceIds = config.systemVoices.map { it.id }
        val voiceStillValid = if (current.selectedVoiceIsSystem) {
            current.selectedVoiceId in systemVoiceIds
        } else {
            current.selectedVoiceId in readyCustomIds
        }

        var nextVoiceId: String? = null
        var nextVoiceIsSystem: Boolean? = null
        if (!voiceStillValid) {
            when {
                systemVoiceIds.isNotEmpty() -> {
                    nextVoiceId = systemVoiceIds.first()
                    nextVoiceIsSystem = true
                }
                readyCustomIds.isNotEmpty() -> {
                    nextVoiceId = readyCustomIds.first()
                    nextVoiceIsSystem = false
                }
            }
        }

        if (nextAsr != null || nextVoiceId != null) {
            livePrefs.updateAndGet {
                it.copy(
                    selectedAsrId = nextAsr ?: it.selectedAsrId,
                    selectedVoiceId = nextVoiceId ?: it.selectedVoiceId,
                    selectedVoiceIsSystem = nextVoiceIsSystem ?: it.selectedVoiceIsSystem,
                )
            }
            prefsStore.updateVoiceSelection(
                asrId = nextAsr,
                voiceId = nextVoiceId,
                isSystem = nextVoiceIsSystem,
            )
        }
    }

    fun refreshThreads() {
        if (livePrefs.get().accessToken.isBlank()) return
        scope.launch {
            runCatching { apiClient.listThreads() }.onSuccess { threads = it }
        }
    }

    fun loadThreadHistory(threadId: String) {
        scope.launch {
            isLoadingMessages = true
            streamError = null
            runCatching { apiClient.fetchThreadMessages(threadId) }
                .onSuccess { resp ->
                    if (activeThreadId == threadId) {
                        messages = resp.messages
                        pendingInterrupt = resp.pendingInterrupt
                    }
                }
                .onFailure { err ->
                    if (activeThreadId == threadId) {
                        streamError = "加载历史消息失败：${err.message}"
                    }
                }
            isLoadingMessages = false
        }
    }

    fun refreshAll() {
        if (livePrefs.get().accessToken.isBlank()) return
        scope.launch {
            runCatching { apiClient.listThreads() }.onSuccess { threads = it }
            runCatching { apiClient.listKnowledgeBases() }.onSuccess { knowledgeBases = it }
            runCatching { apiClient.fetchModelCatalog() }.onSuccess { modelCatalog = it }
            runCatching { apiClient.fetchActiveAnnouncements() }.onSuccess { announcements = it }
            runCatching { apiClient.fetchVoiceConfig() }.onSuccess { reconcileVoiceConfig(it) }
        }
    }

    LaunchedEffect(prefs.accessToken, prefs.serverUrl) {
        if (prefs.accessToken.isNotBlank()) {
            refreshAll()
            if (
                Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                !requestedNotificationPermission &&
                livePrefs.get().autoDownloadUpdates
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

    // 登录后启动检查 + 实时订阅后端构建发布 SSE 推送
    LaunchedEffect(prefs.accessToken, prefs.serverUrl) {
        if (prefs.accessToken.isBlank()) return@LaunchedEffect
        launch {
            appUpdater.checkForUpdate(apiClient).onSuccess { info ->
                if (info != null) {
                    handleIncomingRelease(info)
                }
            }
        }
        appUpdater.subscribeReleaseEvents(apiClient) { info ->
            scope.launch(Dispatchers.Main) {
                handleIncomingRelease(info)
            }
        }
    }

    // 原生返回手势拦截：挂断通话 > 收起抽屉 > 返回主对话页
    BackHandler(enabled = callState.active || drawerState.isOpen || activePage != WorkspacePage.CHAT) {
        when {
            callState.active -> {
                callController.hangUp()
                refreshThreads()
                activeThreadId?.let { loadThreadHistory(it) }
            }
            drawerState.isOpen -> scope.launch { drawerState.close() }
            activePage != WorkspacePage.CHAT -> {
                stopVoicePreview()
                activePage = WorkspacePage.CHAT
            }
        }
    }

    fun applyStreamEvent(assistantId: String, event: ChatSseEvent) {
        when (event) {
            is ChatSseEvent.ThreadTitle -> {
                threads = threads.map {
                    if (it.threadId == event.threadId) it.copy(title = event.title) else it
                }
            }
            is ChatSseEvent.Token -> {
                messages = messages.map { msg ->
                    if (msg.id == assistantId) {
                        msg.copy(
                            content = msg.content + event.content,
                            reasoning = if (!event.reasoning.isNullOrEmpty()) {
                                (msg.reasoning ?: "") + event.reasoning
                            } else {
                                msg.reasoning
                            },
                        )
                    } else msg
                }
            }
            is ChatSseEvent.Answer -> {
                if (event.content.isNotBlank()) {
                    messages = messages.map { msg ->
                        if (msg.id == assistantId) msg.copy(content = event.content) else msg
                    }
                }
            }
            is ChatSseEvent.MessageRemove -> {
                messages = messages.filterNot { it.id == event.messageId }
            }
            is ChatSseEvent.Progress -> {
                messages = messages.map { msg ->
                    if (msg.id == assistantId) {
                        msg.copy(progress = msg.progress + ProgressItem(event.progressId, event.text))
                    } else msg
                }
            }
            is ChatSseEvent.ToolCall -> {
                messages = messages.map { msg ->
                    if (msg.id == assistantId) {
                        msg.copy(toolCalls = msg.toolCalls + ToolCallItem(event.toolCallId, event.name))
                    } else msg
                }
            }
            is ChatSseEvent.ToolResult -> {
                messages = messages.map { msg ->
                    if (msg.id == assistantId) {
                        val updated = msg.toolCalls.map { tc ->
                            if (tc.toolCallId == event.toolCallId) {
                                tc.copy(
                                    output = event.output,
                                    isError = event.isError,
                                    sources = if (event.sources.isNotEmpty()) event.sources else tc.sources,
                                )
                            } else tc
                        }
                        msg.copy(toolCalls = updated)
                    } else msg
                }
            }
            is ChatSseEvent.ComplianceViolation -> {
                messages = messages.map { msg ->
                    if (msg.id == assistantId) {
                        msg.copy(
                            complianceViolation = ComplianceViolationItem(
                                violatedRules = event.violatedRules,
                                notice = event.notice,
                            ),
                        )
                    } else msg
                }
            }
            is ChatSseEvent.Interrupt -> {
                pendingInterrupt = event.interrupt
            }
            is ChatSseEvent.Error -> {
                streamError = event.message
            }
            is ChatSseEvent.Done -> {
                if (event.durationMs != null) {
                    messages = messages.map { msg ->
                        if (msg.id == assistantId) msg.copy(durationMs = event.durationMs) else msg
                    }
                }
            }
            is ChatSseEvent.RunStart -> Unit
        }
    }

    fun sendChatMessage(text: String) {
        if (isStreaming) return
        scope.launch {
            isStreaming = true
            streamError = null
            pendingInterrupt = null

            val targetThreadId = activeThreadId ?: runCatching {
                val created = apiClient.createThread()
                threads = listOf(created) + threads
                activeThreadId = created.threadId
                created.threadId
            }.getOrElse { err ->
                streamError = "创建会话失败：${err.message}"
                isStreaming = false
                return@launch
            }

            val userMsg = ThreadMessageItem(
                id = "local_user_${UUID.randomUUID()}",
                role = "user",
                content = text,
            )
            val assistantId = "local_assistant_${UUID.randomUUID()}"
            val assistantPlaceholder = ThreadMessageItem(
                id = assistantId,
                role = "assistant",
                content = "",
            )
            messages = messages + userMsg + assistantPlaceholder

            val currentPrefs = livePrefs.get()
            val validKbIds = currentPrefs.mountedKbIds.filter { id ->
                knowledgeBases.any { it.kbId == id }
            }
            val validModels = currentPrefs.selectedModels.filterValues { it.isNotBlank() }
            val req = ChatStreamRequest(
                threadId = targetThreadId,
                message = text,
                kbIds = validKbIds,
                models = validModels,
            )

            runCatching {
                apiClient.streamChat(
                    request = req,
                    onCallCreated = { call -> activeChatCall = call },
                    onEvent = { ev ->
                        scope.launch(Dispatchers.Main) {
                            applyStreamEvent(assistantId, ev)
                        }
                    },
                )
            }.onFailure { err ->
                if (err !is CancellationException && activeChatCall?.isCanceled() != true) {
                    streamError = "发送失败：${err.message}"
                }
            }

            activeChatCall = null
            isStreaming = false
            refreshThreads()
            if (activeThreadId == targetThreadId) {
                runCatching { apiClient.fetchThreadMessages(targetThreadId) }.onSuccess { resp ->
                    if (activeThreadId == targetThreadId) {
                        messages = resp.messages
                        pendingInterrupt = resp.pendingInterrupt
                    }
                }
            }
        }
    }

    fun resolveHitlInterrupt(action: String, inputText: String?) {
        val currentThreadId = activeThreadId ?: return
        val interrupt = pendingInterrupt ?: return
        if (isStreaming) return

        scope.launch {
            isStreaming = true
            streamError = null
            pendingInterrupt = null

            val assistantId = "local_resume_${UUID.randomUUID()}"
            messages = messages + ThreadMessageItem(id = assistantId, role = "assistant", content = "")

            val decision = ResumeDecisionPayload(
                action = action,
                data = if (!inputText.isNullOrBlank()) mapOf("input" to inputText) else emptyMap(),
                reason = if (action == "reject") "用户在移动端拒绝执行" else null,
            )

            runCatching {
                apiClient.resumeChat(
                    request = ChatResumeRequest(
                        threadId = currentThreadId,
                        interruptId = interrupt.interruptId,
                        decision = decision,
                    ),
                    onCallCreated = { call -> activeChatCall = call },
                    onEvent = { ev ->
                        scope.launch(Dispatchers.Main) {
                            applyStreamEvent(assistantId, ev)
                        }
                    },
                )
            }.onFailure { err ->
                if (err !is CancellationException && activeChatCall?.isCanceled() != true) {
                    streamError = "恢复执行失败：${err.message}"
                }
            }

            activeChatCall = null
            isStreaming = false
            if (activeThreadId == currentThreadId) {
                runCatching { apiClient.fetchThreadMessages(currentThreadId) }.onSuccess { resp ->
                    if (activeThreadId == currentThreadId) {
                        messages = resp.messages
                        pendingInterrupt = resp.pendingInterrupt
                    }
                }
            }
        }
    }

    fun launchVoiceCallWithConfig(threadId: String?) {
        stopVoicePreview()
        scope.launch {
            if (voiceConfig == null) {
                runCatching { apiClient.fetchVoiceConfig() }.onSuccess { reconcileVoiceConfig(it) }
            }
            if (livePrefs.get().accessToken.isNotBlank()) {
                callController.startCall(threadId)
            }
        }
    }

    val micPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            streamError = null
            launchVoiceCallWithConfig(pendingCallThreadId)
        } else {
            streamError = "请授予麦克风权限以开启实时语音通话"
        }
    }

    fun requestStartVoiceCall() {
        val threadId = activeThreadId
        pendingCallThreadId = threadId
        val granted = ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.RECORD_AUDIO,
        ) == PackageManager.PERMISSION_GRANTED
        if (granted) {
            streamError = null
            launchVoiceCallWithConfig(threadId)
        } else {
            micPermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
        }
    }

    val activeThread = remember(threads, activeThreadId) {
        threads.find { it.threadId == activeThreadId }
    }
    val activeVoiceLabel = remember(prefs.selectedVoiceId, prefs.selectedVoiceIsSystem, voiceConfig) {
        if (prefs.selectedVoiceIsSystem) {
            voiceConfig?.systemVoices?.find { it.id == prefs.selectedVoiceId }?.label ?: prefs.selectedVoiceId
        } else {
            voiceConfig?.voices?.find { it.id == prefs.selectedVoiceId }?.name ?: prefs.selectedVoiceId
        }
    }

    AgentVoiceTheme(
        themeMode = prefs.themeMode,
        dynamicColor = prefs.dynamicColor,
        amoledPureBlack = prefs.amoledPureBlack,
        accentKey = prefs.accentKey,
    ) {
        if (prefs.accessToken.isBlank()) {
            LoginScreen(
                initialServerUrl = prefs.serverUrl,
                initialUsername = prefs.username,
                isLoading = loginLoading,
                errorMessage = loginError,
                onLogin = { serverUrl, username, password ->
                    scope.launch {
                        loginLoading = true
                        loginError = null
                        val cleanedUrl = serverUrl.trim().trimEnd('/')
                        if (cleanedUrl.isNotBlank() && cleanedUrl != livePrefs.get().serverUrl) {
                            prefsStore.updateServerUrl(cleanedUrl)
                            livePrefs.updateAndGet { it.copy(serverUrl = cleanedUrl) }
                        }
                        runCatching {
                            val session = apiClient.login(username.trim(), password)
                            val resolvedName = session.response.user?.username ?: username.trim()
                            livePrefs.updateAndGet {
                                it.copy(
                                    accessToken = session.response.accessToken,
                                    refreshToken = session.refreshToken,
                                    username = resolvedName,
                                )
                            }
                            prefsStore.saveSession(
                                token = session.response.accessToken,
                                username = resolvedName,
                                refreshToken = session.refreshToken,
                            )
                        }.onSuccess {
                            activePage = WorkspacePage.CHAT
                            activeThreadId = null
                            messages = emptyList()
                            refreshAll()
                        }.onFailure { err ->
                            loginError = "登录失败：${err.message}"
                        }
                        loginLoading = false
                    }
                },
            )
        } else {
            Box(modifier = Modifier.fillMaxSize()) {
                ModalNavigationDrawer(
                    drawerState = drawerState,
                    gesturesEnabled = !callState.active,
                    drawerContent = {
                        DrawerContent(
                            username = prefs.username,
                            activePage = activePage,
                            threads = threads,
                            activeThreadId = activeThreadId,
                            onSelectPage = { page ->
                                if (page != WorkspacePage.SETTINGS) stopVoicePreview()
                                activePage = page
                                scope.launch { drawerState.close() }
                            },
                            onNewChat = {
                                stopVoicePreview()
                                activeChatCall?.cancel()
                                activePage = WorkspacePage.CHAT
                                activeThreadId = null
                                messages = emptyList()
                                pendingInterrupt = null
                                streamError = null
                                scope.launch { drawerState.close() }
                            },
                            onSelectThread = { threadId ->
                                stopVoicePreview()
                                activeChatCall?.cancel()
                                activePage = WorkspacePage.CHAT
                                activeThreadId = threadId
                                messages = emptyList()
                                pendingInterrupt = null
                                streamError = null
                                loadThreadHistory(threadId)
                                scope.launch { drawerState.close() }
                            },
                            onRenameThread = { threadId, title ->
                                scope.launch {
                                    runCatching { apiClient.renameThread(threadId, title) }.onSuccess { updated ->
                                        threads = threads.map { if (it.threadId == threadId) updated else it }
                                    }
                                }
                            },
                            onPinThread = { threadId, pinned ->
                                scope.launch {
                                    runCatching { apiClient.pinThread(threadId, pinned) }.onSuccess { updated ->
                                        threads = threads.map { if (it.threadId == threadId) updated else it }
                                    }
                                }
                            },
                            onDeleteThread = { threadId ->
                                scope.launch {
                                    if (activeThreadId == threadId) {
                                        activeChatCall?.cancel()
                                        activeThreadId = null
                                        messages = emptyList()
                                        pendingInterrupt = null
                                    }
                                    threads = threads.filterNot { it.threadId == threadId }
                                    runCatching { apiClient.deleteThread(threadId) }
                                }
                            },
                            onLogout = {
                                scope.launch {
                                    drawerState.close()
                                    stopVoicePreview()
                                    activeChatCall?.cancel()
                                    callController.hangUp()
                                    prefsStore.clearSession()
                                    threads = emptyList()
                                    activeThreadId = null
                                    messages = emptyList()
                                    knowledgeBases = emptyList()
                                    modelCatalog = null
                                    announcements = emptyList()
                                    voiceConfig = null
                                    pendingInterrupt = null
                                    loginError = null
                                }
                            },
                        )
                    },
                ) {
                    when (activePage) {
                        WorkspacePage.CHAT -> ChatWorkspaceScreen(
                            threadTitle = activeThread?.title,
                            messages = messages,
                            isLoadingMessages = isLoadingMessages,
                            isStreaming = isStreaming,
                            streamError = streamError,
                            pendingInterrupt = pendingInterrupt,
                            knowledgeBases = knowledgeBases,
                            mountedKbIds = prefs.mountedKbIds,
                            modelCatalog = modelCatalog,
                            selectedModels = prefs.selectedModels,
                            announcements = announcements,
                            dismissedAnnouncementKeys = prefs.dismissedAnnouncementKeys,
                            voiceLabel = activeVoiceLabel,
                            onOpenDrawer = { scope.launch { drawerState.open() } },
                            onNewChat = {
                                activeChatCall?.cancel()
                                activeThreadId = null
                                messages = emptyList()
                                pendingInterrupt = null
                                streamError = null
                            },
                            onStartVoiceCall = ::requestStartVoiceCall,
                            onSendMessage = ::sendChatMessage,
                            onStopStreaming = {
                                activeChatCall?.cancel()
                                activeChatCall = null
                                isStreaming = false
                            },
                            onToggleKb = { kbId -> scope.launch { prefsStore.toggleKnowledgeBase(kbId) } },
                            onSelectRoleModel = { role, modelId ->
                                scope.launch { prefsStore.updateRoleModel(role, modelId) }
                            },
                            onClearRoleModels = {
                                scope.launch { prefsStore.clearSelectedModels() }
                            },
                            onDismissAnnouncement = { key ->
                                scope.launch { prefsStore.dismissAnnouncement(key) }
                            },
                            onResolveInterrupt = ::resolveHitlInterrupt,
                        )

                        WorkspacePage.KNOWLEDGE -> KnowledgeScreen(
                            knowledgeBases = knowledgeBases,
                            mountedKbIds = prefs.mountedKbIds,
                            onOpenDrawer = { scope.launch { drawerState.open() } },
                            onToggleKb = { kbId -> scope.launch { prefsStore.toggleKnowledgeBase(kbId) } },
                            onRefresh = ::refreshAll,
                        )

                        WorkspacePage.SETTINGS -> SettingsScreen(
                            prefs = prefs,
                            voiceConfig = voiceConfig,
                            statusMessage = settingsStatus,
                            previewLoadingVoiceId = previewLoadingVoiceId,
                            previewPlayingVoiceId = previewPlayingVoiceId,
                            previewError = previewError,
                            updateState = updateState,
                            onBack = {
                                stopVoicePreview()
                                activePage = WorkspacePage.CHAT
                            },
                            onSaveServerUrl = { url ->
                                scope.launch {
                                    prefsStore.updateServerUrl(url)
                                    settingsStatus = "已保存服务端地址"
                                }
                            },
                            onLogout = {
                                scope.launch {
                                    stopVoicePreview()
                                    activeChatCall?.cancel()
                                    callController.hangUp()
                                    prefsStore.clearSession()
                                    threads = emptyList()
                                    activeThreadId = null
                                    messages = emptyList()
                                    knowledgeBases = emptyList()
                                    modelCatalog = null
                                    announcements = emptyList()
                                    voiceConfig = null
                                    pendingInterrupt = null
                                    loginError = null
                                }
                            },
                            onSelectAsr = { asrId ->
                                scope.launch { prefsStore.updateVoiceSelection(asrId = asrId) }
                            },
                            onSelectVoice = { id, isSystem ->
                                scope.launch { prefsStore.updateVoiceSelection(voiceId = id, isSystem = isSystem) }
                            },
                            onPreviewVoice = ::startVoicePreview,
                            onStopPreview = ::stopVoicePreview,
                            onSelectSpeed = { spd ->
                                scope.launch { prefsStore.updateVoiceSelection(speed = spd) }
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
                            onSelectAccentKey = { key ->
                                scope.launch { prefsStore.updateTheme(accentKey = key) }
                            },
                            onToggleAutoDownloadUpdates = { enabled ->
                                scope.launch { prefsStore.updateAutoDownloadUpdates(enabled) }
                            },
                            onCheckUpdate = {
                                scope.launch {
                                    updateState = UpdateState.Checking
                                    appUpdater.checkForUpdate(apiClient)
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
                                triggerDownloadAndInstall(info)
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
                            refreshThreads()
                            activeThreadId?.let { loadThreadHistory(it) }
                        },
                    )
                }
            }
        }
    }
}
