package com.agentreact.android.ui.chat

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.Menu
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SmallFloatingActionButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.media.ComposerAttachment
import com.agentreact.android.core.media.DeviceMediaRepository
import com.agentreact.android.core.network.AnnouncementItem
import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.ModelMetaResponse
import com.agentreact.android.ui.theme.LocalOnToggleTheme
import com.agentreact.android.ui.theme.ThemeToggleButton
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.launch

data class ChatWorkspaceContext(
    val knowledgeEnabled: Boolean = true,
    val knowledgeBases: List<KnowledgeBaseItem>,
    val modelCatalog: ModelMetaResponse?,
    val selectedModels: Map<String, String>,
    val announcements: List<AnnouncementItem>,
    val dismissedAnnouncementKeys: Set<String>,
    val voiceLabel: String,
)

@Stable
internal class ChatComposerStateHolder {
    var inputText by mutableStateOf("")
    var pendingAttachments by mutableStateOf<List<ComposerAttachment>>(emptyList())
    var showAttachmentSheet by mutableStateOf(false)

    fun removeAttachment(attId: String) {
        pendingAttachments = pendingAttachments.filterNot { it.id == attId }
    }

    fun toggleAttachment(att: ComposerAttachment) {
        pendingAttachments = if (pendingAttachments.any { it.uri == att.uri }) {
            pendingAttachments.filterNot { it.uri == att.uri }
        } else if (pendingAttachments.size < 9) {
            pendingAttachments + att
        } else {
            pendingAttachments
        }
    }

    fun addAttachments(added: List<ComposerAttachment>) {
        pendingAttachments = (pendingAttachments + added).distinctBy { it.uri }.take(9)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ChatWorkspaceScreen(
    chatState: ChatUiState,
    workspace: ChatWorkspaceContext,
    mediaRepository: DeviceMediaRepository,
    diagnosticTurnsFlow: StateFlow<Map<String, List<DiagnosticTurn>>> = MutableStateFlow(emptyMap()),
    liveStateJsonFlow: StateFlow<Map<String, String>> = MutableStateFlow(emptyMap()),
    isInspectorOpen: Boolean = false,
    onInspectorOpenChange: (Boolean) -> Unit = {},
    onChatIntent: (ChatIntent) -> Unit,
    onOpenDrawer: () -> Unit,
    onStartVoiceCall: () -> Unit,
    onToggleKb: (String) -> Unit,
    onSelectRoleModel: (role: String, modelId: String?) -> Unit,
    onClearRoleModels: () -> Unit,
    onDismissAnnouncement: (key: String) -> Unit,
) {
    val threadTitle = chatState.activeThread?.title
    val messages = chatState.messages
    val isLoadingMessages = chatState.isLoadingMessages
    val isStreaming = chatState.isStreaming
    val streamError = chatState.streamError
    val pendingInterrupt = chatState.pendingInterrupt
    val knowledgeEnabled = workspace.knowledgeEnabled
    val knowledgeBases = if (knowledgeEnabled) workspace.knowledgeBases else emptyList()
    val mountedKbIds = if (knowledgeEnabled) chatState.mountedKbIds else emptySet()
    val modelCatalog = workspace.modelCatalog
    val selectedModels = workspace.selectedModels
    val announcements = workspace.announcements
    val dismissedAnnouncementKeys = workspace.dismissedAnnouncementKeys
    val voiceLabel = workspace.voiceLabel
    val onSendMessage: (String) -> Unit = { text -> onChatIntent(ChatIntent.SendMessage(text, knowledgeBases)) }
    val onStopStreaming: () -> Unit = { onChatIntent(ChatIntent.StopStreaming) }
    val onResolveInterrupt: (String, String?) -> Unit = { action, input ->
        onChatIntent(ChatIntent.ResolveInterrupt(action, input))
    }
    val scope = rememberCoroutineScope()
    val focusManager = LocalFocusManager.current
    val keyboardController = LocalSoftwareKeyboardController.current
    val composerState = remember { ChatComposerStateHolder() }
    var showKbSheet by remember { mutableStateOf(false) }
    var showModelSheet by remember { mutableStateOf(false) }
    var openInspectorTabs by remember { mutableStateOf<List<InspectorBrowserTab>>(emptyList()) }
    var activeInspectorTabId by remember { mutableStateOf(INSPECTOR_SSE_TAB_ID) }
    var nextBlankTabSeq by remember { mutableIntStateOf(1) }
    val listState = rememberLazyListState()

    val dismissInputOverlays: () -> Unit = {
        focusManager.clearFocus(force = true)
        keyboardController?.hide()
        composerState.showAttachmentSheet = false
    }

    BackHandler(enabled = isInspectorOpen) {
        onInspectorOpenChange(false)
    }

    LaunchedEffect(knowledgeEnabled) {
        if (!knowledgeEnabled) {
            showKbSheet = false
        }
    }

    LaunchedEffect(chatState.activeThreadId) {
        openInspectorTabs = emptyList()
        activeInspectorTabId = INSPECTOR_SSE_TAB_ID
        nextBlankTabSeq = 1
    }

    LaunchedEffect(isInspectorOpen, chatState.activeThreadId) {
        if (isInspectorOpen && !chatState.activeThreadId.isNullOrBlank()) {
            onChatIntent(ChatIntent.LoadThreadState)
        }
    }

    val mountedKbs = remember(knowledgeBases, mountedKbIds) {
        knowledgeBases.filter { it.kbId in mountedKbIds }
    }
    val kbNameMap = remember(knowledgeBases) {
        knowledgeBases.associate { it.kbId to it.name }
    }
    val openCitationTab: (OrderedCitation) -> Unit = { citation ->
        val tabId = citation.inspectorTabId()
        if (openInspectorTabs.any { it.id == tabId }) {
            openInspectorTabs = openInspectorTabs.map { tab ->
                if (tab.id == tabId) InspectorBrowserTab.SourceTab(tabId, citation) else tab
            }
        } else {
            openInspectorTabs = openInspectorTabs + InspectorBrowserTab.SourceTab(tabId, citation)
        }
        activeInspectorTabId = tabId
        onInspectorOpenChange(true)
    }

    val density = LocalDensity.current
    val imeInsets = WindowInsets.ime
    val isNearBottom by remember {
        derivedStateOf {
            val total = listState.layoutInfo.totalItemsCount
            if (total == 0) true
            else {
                val lastVisible = listState.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0
                lastVisible >= total - 2
            }
        }
    }

    // 列表开始滚动时立即收起软键盘并关闭底部扩展托盘（通过 snapshotFlow 避免滚动期触发重组）
    LaunchedEffect(listState) {
        snapshotFlow { listState.isScrollInProgress }
            .distinctUntilChanged()
            .filter { it }
            .collect {
                focusManager.clearFocus(force = true)
                keyboardController?.hide()
                composerState.showAttachmentSheet = false
            }
    }

    // 参考 ChatGPT / Gemini / Claude：当软键盘弹起导致消息视口高度缩小时，
    // 逐帧同步向上滚动相同像素，确保最新回复紧贴输入框上方不被键盘遮挡。
    LaunchedEffect(listState) {
        var prevViewportHeight = 0
        snapshotFlow { listState.layoutInfo.viewportSize.height }
            .collect { height ->
                if (prevViewportHeight > 0 && height > 0 && height < prevViewportHeight && listState.layoutInfo.totalItemsCount > 0) {
                    val delta = (prevViewportHeight - height).toFloat()
                    listState.scrollBy(delta)
                }
                prevViewportHeight = height
            }
    }

    // 键盘打开时自动收起底部扩展托盘，并在用户处于底部附近时贴底展示最新回复
    LaunchedEffect(imeInsets, density) {
        snapshotFlow { imeInsets.getBottom(density) > 0 }
            .distinctUntilChanged()
            .filter { it }
            .collect {
                if (composerState.showAttachmentSheet) {
                    composerState.showAttachmentSheet = false
                }
                if (isNearBottom && listState.layoutInfo.totalItemsCount > 0) {
                    listState.scrollToItem(listState.layoutInfo.totalItemsCount - 1, scrollOffset = Int.MAX_VALUE)
                }
            }
    }

    // 新消息 / 流式输出增量时：仅当用户在底部附近（或刚发出新消息）自动跟随滚到底部
    LaunchedEffect(messages.size, pendingInterrupt?.interruptId) {
        if (listState.layoutInfo.totalItemsCount > 0) {
            listState.animateScrollToItem(listState.layoutInfo.totalItemsCount - 1)
        }
    }
    LaunchedEffect(messages.lastOrNull()?.content?.length) {
        if (isNearBottom && listState.layoutInfo.totalItemsCount > 0) {
            listState.scrollToItem(listState.layoutInfo.totalItemsCount - 1, scrollOffset = Int.MAX_VALUE)
        }
    }

    Box(modifier = Modifier.fillMaxSize()) {
        Scaffold(
            containerColor = MaterialTheme.colorScheme.background,
            topBar = {
                val onToggleTheme = LocalOnToggleTheme.current
                Column(modifier = Modifier.fillMaxWidth()) {
                    TopAppBar(
                        colors = TopAppBarDefaults.topAppBarColors(
                            containerColor = MaterialTheme.colorScheme.background,
                        ),
                        navigationIcon = {
                            Surface(
                                shape = CircleShape,
                                color = MaterialTheme.colorScheme.surfaceContainerLow,
                                border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
                                modifier = Modifier
                                    .padding(start = 12.dp, end = 8.dp)
                                    .size(40.dp)
                                    .clip(CircleShape)
                                    .clickable {
                                        dismissInputOverlays()
                                        onOpenDrawer()
                                    },
                            ) {
                                Box(contentAlignment = Alignment.Center) {
                                    Icon(
                                        imageVector = Icons.Rounded.Menu,
                                        contentDescription = "打开侧栏",
                                        tint = MaterialTheme.colorScheme.onSurface,
                                        modifier = Modifier.size(20.dp),
                                    )
                                }
                            }
                        },
                        title = {
                            Text(
                                text = threadTitle?.takeIf { it.isNotBlank() } ?: "Universal Agent",
                                style = MaterialTheme.typography.titleMedium,
                                color = MaterialTheme.colorScheme.onSurface,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        },
                        actions = {
                            ThemeToggleButton(
                                onToggle = onToggleTheme,
                                size = 40.dp,
                                containerColor = Color.Transparent,
                            )
                            Spacer(modifier = Modifier.width(4.dp))
                            FilledTonalIconButton(
                                onClick = {
                                    val nextOpen = !isInspectorOpen
                                    if (nextOpen) {
                                        dismissInputOverlays()
                                    }
                                    onInspectorOpenChange(nextOpen)
                                },
                                modifier = Modifier
                                    .padding(end = 12.dp)
                                    .size(40.dp),
                                colors = IconButtonDefaults.filledTonalIconButtonColors(
                                    containerColor = if (isInspectorOpen) {
                                        MaterialTheme.colorScheme.primary.copy(alpha = 0.14f)
                                    } else {
                                        MaterialTheme.colorScheme.surfaceContainerLow
                                    },
                                    contentColor = if (isInspectorOpen) {
                                        MaterialTheme.colorScheme.primary
                                    } else {
                                        MaterialTheme.colorScheme.onSurface
                                    },
                                ),
                            ) {
                                Icon(
                                    imageVector = PanelRightIcon,
                                    contentDescription = if (isInspectorOpen) "收起右侧面板" else "展开右侧面板",
                                    modifier = Modifier.size(20.dp),
                                )
                            }
                        },
                    )
                    HorizontalDivider(
                        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.6f),
                        thickness = 1.dp,
                    )
                }
            },
            bottomBar = {
                ChatComposerBar(
                    mediaRepository = mediaRepository,
                    composerState = composerState,
                    isStreaming = isStreaming,
                    knowledgeEnabled = knowledgeEnabled,
                    mountedKbs = mountedKbs,
                    customModelCount = selectedModels.size,
                    hasModelCatalog = modelCatalog?.roleOptions?.any { it.models.isNotEmpty() } == true,
                    onRemoveKb = onToggleKb,
                    onHideKeyboard = {
                        focusManager.clearFocus(force = true)
                        keyboardController?.hide()
                    },
                    onOpenKnowledgeBase = { showKbSheet = true },
                    onOpenModelPicker = { showModelSheet = true },
                    onSend = { text, attachments ->
                        if ((text.isNotEmpty() || attachments.isNotEmpty()) && !isStreaming) {
                            onChatIntent(
                                ChatIntent.SendMessage(
                                    text = text,
                                    knowledgeBases = knowledgeBases,
                                    attachments = attachments,
                                ),
                            )
                        }
                    },
                    onStop = onStopStreaming,
                    onStartVoiceCall = onStartVoiceCall,
                )
            },
        ) { innerPadding ->
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(innerPadding),
            ) {
                AnnouncementBannerStrip(
                    announcements = announcements,
                    dismissedKeys = dismissedAnnouncementKeys,
                    onDismiss = onDismissAnnouncement,
                )

                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .weight(1f)
                        .pointerInput(Unit) {
                            detectTapGestures(onTap = { dismissInputOverlays() })
                        },
                ) {
                    when {
                        isLoadingMessages && messages.isEmpty() -> {
                            Column(
                                modifier = Modifier.align(Alignment.Center),
                                horizontalAlignment = Alignment.CenterHorizontally,
                                verticalArrangement = Arrangement.spacedBy(12.dp),
                            ) {
                                CircularProgressIndicator(
                                    modifier = Modifier.size(28.dp),
                                    strokeWidth = 2.5.dp,
                                )
                                Text(
                                    text = "正在加载历史消息…",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                        messages.isEmpty() -> {
                            ChatWelcomeStage(
                                voiceLabel = voiceLabel,
                                errorMessage = streamError,
                                onPickPrompt = { prompt ->
                                    if (!isStreaming) onSendMessage(prompt)
                                },
                                onStartVoiceCall = onStartVoiceCall,
                                onScrollDismissInput = dismissInputOverlays,
                            )
                        }
                        else -> {
                            LazyColumn(
                                state = listState,
                                modifier = Modifier.fillMaxSize(),
                                contentPadding = PaddingValues(horizontal = 16.dp, vertical = 14.dp),
                                verticalArrangement = Arrangement.spacedBy(18.dp),
                            ) {
                                val latestAssistantId = messages.lastOrNull { it.role != "user" }?.id
                                items(messages, key = { it.id }) { msg ->
                                    if (msg.role == "user") {
                                        UserMessageBubble(
                                            message = msg,
                                            onEditMessage = { content ->
                                                composerState.inputText = content
                                            },
                                        )
                                    } else {
                                        AssistantMessageBlock(
                                            message = msg,
                                            kbNameMap = kbNameMap,
                                            isStreamingThis = isStreaming && msg.id == messages.lastOrNull()?.id,
                                            showFooterActions = msg.id == latestAssistantId,
                                            onInspectCitation = { citation ->
                                                dismissInputOverlays()
                                                openCitationTab(citation)
                                            },
                                        )
                                    }
                                }

                                if (pendingInterrupt != null) {
                                    item(key = "interrupt_${pendingInterrupt.interruptId}") {
                                        HitlInterruptCard(
                                            interrupt = pendingInterrupt,
                                            onResolve = onResolveInterrupt,
                                        )
                                    }
                                }

                                if (!streamError.isNullOrBlank()) {
                                    item(key = "stream_error") {
                                        ErrorBannerCard(message = streamError)
                                    }
                                }
                            }

                            androidx.compose.animation.AnimatedVisibility(
                                visible = !isNearBottom && messages.isNotEmpty(),
                                modifier = Modifier
                                    .align(Alignment.BottomEnd)
                                    .padding(end = 16.dp, bottom = 12.dp),
                            ) {
                                SmallFloatingActionButton(
                                    onClick = {
                                        scope.launch {
                                            val total = listState.layoutInfo.totalItemsCount
                                            if (total > 0) {
                                                listState.animateScrollToItem(total - 1)
                                            }
                                        }
                                    },
                                    shape = CircleShape,
                                    containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                                    contentColor = MaterialTheme.colorScheme.onSurface,
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.KeyboardArrowDown,
                                        contentDescription = "回到底部",
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }

        ChatInspectorHost(
            visible = isInspectorOpen,
            threadId = chatState.activeThreadId,
            diagnosticTurnsFlow = diagnosticTurnsFlow,
            liveStateJsonFlow = liveStateJsonFlow,
            isLoadingThreadState = chatState.isLoadingThreadState,
            openTabs = openInspectorTabs,
            activeTabId = activeInspectorTabId,
            onSelectTab = { activeInspectorTabId = it },
            onNewWebTab = {
                val newId = "web-tab-$nextBlankTabSeq"
                nextBlankTabSeq += 1
                openInspectorTabs = openInspectorTabs + InspectorBrowserTab.WebTab(id = newId)
                activeInspectorTabId = newId
            },
            onUpdateWebTab = { tabId, url, title ->
                openInspectorTabs = openInspectorTabs.map { tab ->
                    if (tab is InspectorBrowserTab.WebTab && tab.id == tabId) {
                        val nextTitle = title?.takeIf { it.isNotBlank() }
                            ?: tab.title.takeIf { it != "新标签页" }
                            ?: url.removePrefix("https://").removePrefix("http://").substringBefore("/").ifBlank { "新标签页" }
                        tab.copy(url = url, title = nextTitle)
                    } else {
                        tab
                    }
                }
            },
            onCloseTab = { tabId ->
                val idx = openInspectorTabs.indexOfFirst { it.id == tabId }
                val remaining = openInspectorTabs.filterNot { it.id == tabId }
                openInspectorTabs = remaining
                if (activeInspectorTabId == tabId) {
                    activeInspectorTabId = remaining.getOrNull((idx - 1).coerceAtLeast(0))?.id
                        ?: INSPECTOR_SSE_TAB_ID
                }
            },
            onRefreshState = {
                onChatIntent(ChatIntent.LoadThreadState)
            },
            onDismiss = { onInspectorOpenChange(false) },
        )
    }

    if (showKbSheet && knowledgeEnabled) {
        KnowledgeBaseMountSheet(
            knowledgeBases = knowledgeBases,
            mountedKbIds = mountedKbIds,
            onToggleKb = onToggleKb,
            onDismiss = { showKbSheet = false },
        )
    }

    if (showModelSheet) {
        RoleModelPickerSheet(
            catalog = modelCatalog,
            selectedModels = selectedModels,
            isStreaming = isStreaming,
            onSelectModel = onSelectRoleModel,
            onClearAll = onClearRoleModels,
            onDismiss = { showModelSheet = false },
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun KnowledgeBaseMountSheet(
    knowledgeBases: List<KnowledgeBaseItem>,
    mountedKbIds: Set<String>,
    onToggleKb: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp, vertical = 8.dp),
        ) {
            Text(
                text = "挂载知识库到当前对话",
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
            )
            Spacer(modifier = Modifier.height(4.dp))
            Text(
                text = "仅对当前对话生效，新建或切换对话时默认不挂载",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(modifier = Modifier.height(12.dp))
            if (knowledgeBases.isEmpty()) {
                Text(
                    text = "暂无可用知识库，请先在网页端或知识库页创建并入库文档",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(vertical = 16.dp),
                )
            } else {
                knowledgeBases.forEach { kb ->
                    val checked = kb.kbId in mountedKbIds
                    Surface(
                        shape = RoundedCornerShape(14.dp),
                        color = if (checked) {
                            MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.45f)
                        } else {
                            Color.Transparent
                        },
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(vertical = 2.dp)
                            .clip(RoundedCornerShape(14.dp))
                            .clickable { onToggleKb(kb.kbId) },
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(vertical = 8.dp, horizontal = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Box(
                                modifier = Modifier
                                    .size(36.dp)
                                    .clip(RoundedCornerShape(10.dp))
                                    .background(MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.7f)),
                                contentAlignment = Alignment.Center,
                            ) {
                                Icon(
                                    imageVector = Icons.AutoMirrored.Rounded.MenuBook,
                                    contentDescription = null,
                                    tint = MaterialTheme.colorScheme.primary,
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                            Spacer(modifier = Modifier.width(12.dp))
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = kb.name,
                                    style = MaterialTheme.typography.bodyLarge,
                                    fontWeight = FontWeight.Medium,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    text = "${kb.readyDocCount} 份就绪文档 · 共 ${kb.documents.size} 份",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                            Checkbox(
                                checked = checked,
                                onCheckedChange = { onToggleKb(kb.kbId) },
                            )
                        }
                    }
                }
            }
            Spacer(modifier = Modifier.height(16.dp))
        }
    }
}

@Composable
private fun ChatInspectorHost(
    visible: Boolean,
    threadId: String?,
    diagnosticTurnsFlow: StateFlow<Map<String, List<DiagnosticTurn>>>,
    liveStateJsonFlow: StateFlow<Map<String, String>>,
    isLoadingThreadState: Boolean,
    openTabs: List<InspectorBrowserTab>,
    activeTabId: String,
    onSelectTab: (String) -> Unit,
    onNewWebTab: () -> Unit,
    onUpdateWebTab: (tabId: String, url: String, title: String?) -> Unit,
    onCloseTab: (String) -> Unit,
    onRefreshState: () -> Unit,
    onDismiss: () -> Unit,
) {
    // 仅在 Inspector 打开时订阅诊断与状态流，避免常规流式输出期间触发额外重组
    val diagnosticTurns: List<DiagnosticTurn>
    val threadStateJson: String?
    if (visible) {
        val turnsByThread by diagnosticTurnsFlow.collectAsState()
        val stateJsonByThread by liveStateJsonFlow.collectAsState()
        diagnosticTurns = threadId?.let { turnsByThread[it] }.orEmpty()
        threadStateJson = threadId?.let { stateJsonByThread[it] }
    } else {
        diagnosticTurns = emptyList()
        threadStateJson = null
    }
    ChatInspectorDrawer(
        visible = visible,
        threadId = threadId,
        diagnosticTurns = diagnosticTurns,
        threadStateJson = threadStateJson,
        isLoadingThreadState = isLoadingThreadState,
        openTabs = openTabs,
        activeTabId = activeTabId,
        onSelectTab = onSelectTab,
        onNewWebTab = onNewWebTab,
        onUpdateWebTab = onUpdateWebTab,
        onCloseTab = onCloseTab,
        onRefreshState = onRefreshState,
        onDismiss = onDismiss,
    )
}

@Composable
internal fun ErrorBannerCard(message: String) {
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = MaterialTheme.colorScheme.errorContainer,
        border = BorderStroke(0.8.dp, MaterialTheme.colorScheme.error.copy(alpha = 0.25f)),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(
                imageVector = Icons.Rounded.ErrorOutline,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onErrorContainer,
                modifier = Modifier.size(18.dp),
            )
            Text(
                text = message,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onErrorContainer,
                modifier = Modifier.weight(1f),
            )
        }
    }
}
