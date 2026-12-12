package com.agentreact.android.ui.chat

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material.icons.rounded.AutoAwesome
import androidx.compose.material.icons.rounded.Build
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.EditNote
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material.icons.rounded.ExpandLess
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.Explore
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.Menu
import androidx.compose.material.icons.rounded.Psychology
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.InputChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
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
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.media.AttachmentMessageComposer
import com.agentreact.android.core.media.ComposerAttachment
import com.agentreact.android.core.media.DeviceMediaRepository
import com.agentreact.android.core.network.AnnouncementItem
import com.agentreact.android.core.network.InterruptPayload
import com.agentreact.android.core.network.KnowledgeBaseItem
import com.agentreact.android.core.network.ModelMetaResponse
import com.agentreact.android.core.network.ThreadMessageItem
import com.agentreact.android.ui.theme.FlPillShape
import com.agentreact.android.ui.theme.FlTonalCard
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.launch

private data class BentoPromptCard(
    val title: String,
    val prompt: String,
    val icon: ImageVector,
)

private val BENTO_QUICK_PROMPTS = listOf(
    BentoPromptCard(
        title = "今日待办",
        prompt = "帮我梳理今天的工作重点和待办清单",
        icon = Icons.Rounded.CheckCircle,
    ),
    BentoPromptCard(
        title = "邮件润色",
        prompt = "把这段文字润色成简洁礼貌的邮件",
        icon = Icons.Rounded.EditNote,
    ),
    BentoPromptCard(
        title = "知识库检索",
        prompt = "检索我的知识库，总结里面的核心资料",
        icon = Icons.AutoMirrored.Rounded.MenuBook,
    ),
    BentoPromptCard(
        title = "周末灵感",
        prompt = "给我 3 个周末放松又充实的安排建议",
        icon = Icons.Rounded.Explore,
    ),
)

data class ChatWorkspaceContext(
    val knowledgeBases: List<KnowledgeBaseItem>,
    val mountedKbIds: Set<String>,
    val modelCatalog: ModelMetaResponse?,
    val selectedModels: Map<String, String>,
    val announcements: List<AnnouncementItem>,
    val dismissedAnnouncementKeys: Set<String>,
    val voiceLabel: String,
)

@Stable
private class ChatComposerStateHolder {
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
    val knowledgeBases = workspace.knowledgeBases
    val mountedKbIds = workspace.mountedKbIds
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
                TopAppBar(
                    colors = TopAppBarDefaults.topAppBarColors(
                        containerColor = MaterialTheme.colorScheme.background,
                    ),
                    navigationIcon = {
                        IconButton(
                            onClick = {
                                dismissInputOverlays()
                                onOpenDrawer()
                            },
                        ) {
                            Icon(Icons.Rounded.Menu, contentDescription = "打开侧栏")
                        }
                    },
                    title = {
                        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Text(
                                text = threadTitle?.takeIf { it.isNotBlank() } ?: "Universal Agent",
                                style = MaterialTheme.typography.titleMedium,
                                fontWeight = FontWeight.SemiBold,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            val subtitleParts = buildList {
                                if (mountedKbs.isNotEmpty()) add("知识库 ${mountedKbs.size}")
                            }
                            if (subtitleParts.isNotEmpty()) {
                                Surface(
                                    shape = FlPillShape,
                                    color = MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.72f),
                                ) {
                                    Text(
                                        text = subtitleParts.joinToString(" · "),
                                        style = MaterialTheme.typography.labelSmall,
                                        fontWeight = FontWeight.Medium,
                                        color = MaterialTheme.colorScheme.onPrimaryContainer,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 1.dp),
                                    )
                                }
                            }
                        }
                    },
                    actions = {
                        FilledTonalIconButton(
                            onClick = {
                                val nextOpen = !isInspectorOpen
                                if (nextOpen) {
                                    dismissInputOverlays()
                                }
                                onInspectorOpenChange(nextOpen)
                            },
                            modifier = Modifier
                                .padding(end = 8.dp)
                                .size(36.dp),
                            colors = IconButtonDefaults.filledTonalIconButtonColors(
                                containerColor = if (isInspectorOpen) {
                                    MaterialTheme.colorScheme.primaryContainer
                                } else {
                                    MaterialTheme.colorScheme.surfaceContainerHigh
                                },
                                contentColor = if (isInspectorOpen) {
                                    MaterialTheme.colorScheme.onPrimaryContainer
                                } else {
                                    MaterialTheme.colorScheme.onSurface
                                },
                            ),
                        ) {
                            Icon(
                                imageVector = PanelRightIcon,
                                contentDescription = if (isInspectorOpen) "收起右侧面板" else "展开右侧面板",
                                modifier = Modifier.size(19.dp),
                            )
                        }
                    },
                )
            },
            bottomBar = {
                ChatComposerBar(
                    mediaRepository = mediaRepository,
                    composerState = composerState,
                    isStreaming = isStreaming,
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

    if (showKbSheet) {
        ModalBottomSheet(
            onDismissRequest = { showKbSheet = false },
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
                    text = "文字对话与实时语音通话共用已选知识库",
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
private fun ErrorBannerCard(message: String) {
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

@Composable
private fun ChatWelcomeStage(
    voiceLabel: String,
    errorMessage: String?,
    onPickPrompt: (String) -> Unit,
    onStartVoiceCall: () -> Unit,
    onScrollDismissInput: () -> Unit,
) {
    val promptRows = remember { BENTO_QUICK_PROMPTS.chunked(2) }
    val welcomeListState = rememberLazyListState()
    LaunchedEffect(welcomeListState) {
        snapshotFlow { welcomeListState.isScrollInProgress }
            .distinctUntilChanged()
            .filter { it }
            .collect { onScrollDismissInput() }
    }
    LazyColumn(
        state = welcomeListState,
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(horizontal = 18.dp, vertical = 20.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        if (!errorMessage.isNullOrBlank()) {
            item(key = "welcome_error") {
                ErrorBannerCard(message = errorMessage)
            }
        }

        item {
            Spacer(modifier = Modifier.height(16.dp))
            Box(
                modifier = Modifier
                    .size(64.dp)
                    .clip(RoundedCornerShape(20.dp))
                    .background(MaterialTheme.colorScheme.primaryContainer),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Icons.Rounded.AutoAwesome,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onPrimaryContainer,
                    modifier = Modifier.size(30.dp),
                )
            }
            Spacer(modifier = Modifier.height(14.dp))
            Text(
                text = "你好，有什么我可以帮你的？",
                style = MaterialTheme.typography.headlineSmall,
                fontWeight = FontWeight.Bold,
                color = MaterialTheme.colorScheme.onSurface,
            )
            Spacer(modifier = Modifier.height(4.dp))
            Text(
                text = "多轮对话 · 知识库检索 · 全双工实时语音",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(modifier = Modifier.height(10.dp))
        }

        item {
            FlTonalCard(
                modifier = Modifier.fillMaxWidth(),
                containerColor = MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.45f),
                borderColor = MaterialTheme.colorScheme.primary.copy(alpha = 0.2f),
                contentPadding = PaddingValues(horizontal = 16.dp, vertical = 14.dp),
                onClick = onStartVoiceCall,
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(
                        modifier = Modifier
                            .size(44.dp)
                            .clip(RoundedCornerShape(14.dp))
                            .background(MaterialTheme.colorScheme.primary),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.GraphicEq,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.onPrimary,
                            modifier = Modifier.size(22.dp),
                        )
                    }
                    Spacer(modifier = Modifier.width(12.dp))
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = "发起实时语音通话",
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.SemiBold,
                            color = MaterialTheme.colorScheme.onSurface,
                        )
                        Spacer(modifier = Modifier.height(2.dp))
                        Text(
                            text = "音色：$voiceLabel · 随时开口打断",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    Icon(
                        imageVector = Icons.Rounded.ChevronRight,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.size(20.dp),
                    )
                }
            }
        }

        items(promptRows) { rowItems ->
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(IntrinsicSize.Max),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                rowItems.forEach { card ->
                    FlTonalCard(
                        modifier = Modifier
                            .weight(1f)
                            .fillMaxHeight(),
                        contentPadding = PaddingValues(14.dp),
                        onClick = { onPickPrompt(card.prompt) },
                    ) {
                        Box(
                            modifier = Modifier
                                .size(34.dp)
                                .clip(RoundedCornerShape(10.dp))
                                .background(MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.65f)),
                            contentAlignment = Alignment.Center,
                        ) {
                            Icon(
                                imageVector = card.icon,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onPrimaryContainer,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                        Spacer(modifier = Modifier.height(10.dp))
                        Text(
                            text = card.title,
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.SemiBold,
                            color = MaterialTheme.colorScheme.onSurface,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Spacer(modifier = Modifier.height(4.dp))
                        Text(
                            text = card.prompt,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun UserMessageBubble(
    message: ThreadMessageItem,
    onEditMessage: (String) -> Unit,
) {
    val clipboard = LocalClipboardManager.current
    var expanded by remember(message.id) { mutableStateOf(false) }
    var canExpand by remember(message.id) { mutableStateOf(false) }
    var menuOpen by remember(message.id) { mutableStateOf(false) }
    val bubbleShape = RoundedCornerShape(topStart = 20.dp, topEnd = 6.dp, bottomStart = 20.dp, bottomEnd = 20.dp)

    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.End,
    ) {
        Box {
            Surface(
                shape = bubbleShape,
                color = MaterialTheme.colorScheme.primaryContainer,
                modifier = Modifier
                    .widthIn(max = 300.dp)
                    .animateContentSize()
                    .clip(bubbleShape)
                    .combinedClickable(
                        onClick = {
                            if (canExpand) {
                                expanded = !expanded
                            }
                        },
                        onLongClick = {
                            menuOpen = true
                        },
                    ),
            ) {
                Box {
                    Text(
                        text = message.content,
                        style = MaterialTheme.typography.bodyLarge,
                        color = MaterialTheme.colorScheme.onPrimaryContainer,
                        maxLines = if (expanded) Int.MAX_VALUE else 4,
                        overflow = TextOverflow.Ellipsis,
                        onTextLayout = { layoutResult ->
                            if (!expanded && layoutResult.hasVisualOverflow) {
                                canExpand = true
                            }
                        },
                        modifier = Modifier.padding(
                            start = 15.dp,
                            top = 10.dp,
                            end = if (canExpand) 30.dp else 15.dp,
                            bottom = if (canExpand) 14.dp else 10.dp,
                        ),
                    )
                    if (canExpand) {
                        Icon(
                            imageVector = if (expanded) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                            contentDescription = if (expanded) "收起" else "展开全部",
                            tint = MaterialTheme.colorScheme.onPrimaryContainer.copy(alpha = 0.72f),
                            modifier = Modifier
                                .align(Alignment.BottomEnd)
                                .padding(end = 8.dp, bottom = 6.dp)
                                .size(18.dp),
                        )
                    }
                }
            }

            DropdownMenu(
                expanded = menuOpen,
                onDismissRequest = { menuOpen = false },
                modifier = Modifier.widthIn(min = 148.dp),
            ) {
                DropdownMenuItem(
                    text = { Text("复制") },
                    leadingIcon = {
                        Icon(
                            imageVector = Icons.Rounded.ContentCopy,
                            contentDescription = null,
                            modifier = Modifier.size(18.dp),
                        )
                    },
                    onClick = {
                        menuOpen = false
                        clipboard.setText(AnnotatedString(message.content))
                    },
                )
                DropdownMenuItem(
                    text = { Text("修改") },
                    leadingIcon = {
                        Icon(
                            imageVector = Icons.Rounded.Edit,
                            contentDescription = null,
                            modifier = Modifier.size(18.dp),
                        )
                    },
                    onClick = {
                        menuOpen = false
                        onEditMessage(message.content)
                    },
                )
            }
        }
    }
}

@Composable
private fun AssistantMessageBlock(
    message: ThreadMessageItem,
    kbNameMap: Map<String, String>,
    isStreamingThis: Boolean,
    showFooterActions: Boolean,
    onInspectCitation: (OrderedCitation) -> Unit,
) {
    var reasoningExpanded by remember(message.id) { mutableStateOf(false) }
    // 对齐网页端：正文到达前自动展开实时步骤，一旦正文开始显示便折叠过程
    var toolsExpanded by remember(message.id) {
        mutableStateOf(isStreamingThis && message.content.isBlank())
    }
    var userToggledTools by remember(message.id) { mutableStateOf(false) }
    var copied by remember(message.id) { mutableStateOf(false) }
    val clipboard = LocalClipboardManager.current

    LaunchedEffect(isStreamingThis, message.content.isNotBlank()) {
        if (!userToggledTools) {
            toolsExpanded = isStreamingThis && message.content.isBlank()
        }
    }

    LaunchedEffect(copied) {
        if (copied) {
            delay(1500)
            copied = false
        }
    }

    val allSources = remember(message.toolCalls) {
        message.toolCalls.flatMap { it.sources }
    }
    val citations = remember(message.content, allSources, kbNameMap) {
        buildTurnCitations(message.content, allSources, kbNameMap)
    }

    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (!message.reasoning.isNullOrBlank()) {
            Surface(
                shape = RoundedCornerShape(16.dp),
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                border = BorderStroke(0.6.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.3f)),
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(16.dp))
                    .clickable { reasoningExpanded = !reasoningExpanded },
            ) {
                Column(modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Box(
                            modifier = Modifier
                                .size(24.dp)
                                .clip(RoundedCornerShape(7.dp))
                                .background(MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.72f)),
                            contentAlignment = Alignment.Center,
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Psychology,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.primary,
                                modifier = Modifier.size(14.dp),
                            )
                        }
                        Text(
                            text = if (isStreamingThis && message.content.isBlank()) "深度思考中…" else "已深度思考",
                            style = MaterialTheme.typography.labelMedium,
                            fontWeight = FontWeight.SemiBold,
                            color = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.weight(1f),
                        )
                        Icon(
                            imageVector = if (reasoningExpanded) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                    AnimatedVisibility(visible = reasoningExpanded) {
                        Row(
                            modifier = Modifier
                                .padding(top = 8.dp)
                                .height(IntrinsicSize.Min),
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Box(
                                modifier = Modifier
                                    .width(2.5.dp)
                                    .fillMaxHeight()
                                    .clip(FlPillShape)
                                    .background(MaterialTheme.colorScheme.primary.copy(alpha = 0.45f)),
                            )
                            Text(
                                text = message.reasoning,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }
                }
            }
        }

        if (message.toolCalls.isNotEmpty() || message.progress.isNotEmpty()) {
            val latestProgress = message.progress.lastOrNull()?.text
            val stepSummary = when {
                isStreamingThis && message.content.isBlank() -> latestProgress ?: "执行中…"
                message.durationMs != null && message.durationMs > 0 -> "用时 ${formatElapsedMs(message.durationMs)}"
                else -> latestProgress ?: "已调用 ${message.toolCalls.size} 项工具"
            }
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                border = BorderStroke(0.6.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.3f)),
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(14.dp))
                    .clickable {
                        userToggledTools = true
                        toolsExpanded = !toolsExpanded
                    },
            ) {
                Column(modifier = Modifier.padding(horizontal = 12.dp, vertical = 9.dp)) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Box(
                            modifier = Modifier
                                .size(24.dp)
                                .clip(RoundedCornerShape(7.dp))
                                .background(MaterialTheme.colorScheme.tertiaryContainer.copy(alpha = 0.72f)),
                            contentAlignment = Alignment.Center,
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Build,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.tertiary,
                                modifier = Modifier.size(13.dp),
                            )
                        }
                        Text(
                            text = stepSummary,
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        Icon(
                            imageVector = if (toolsExpanded) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(16.dp),
                        )
                    }
                    AnimatedVisibility(visible = toolsExpanded) {
                        Column(
                            modifier = Modifier.padding(top = 8.dp, start = 4.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            message.progress.forEach { p ->
                                Text(
                                    text = "• ${p.text}",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                            message.toolCalls.forEach { tc ->
                                Text(
                                    text = "工具：${tc.name}${if (tc.isError) "（失败）" else ""}",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = if (tc.isError) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                    }
                }
            }
        }

        val violation = message.complianceViolation
        if (violation != null) {
            ComplianceViolationCard(violation = violation)
        } else {
            if (message.content.isNotBlank()) {
                MarkdownText(
                    markdown = message.content,
                    sourceNumbers = citations.numberById,
                    modifier = Modifier.fillMaxWidth(),
                )
            } else if (isStreamingThis) {
                StreamingDotsIndicator()
            }

            if (citations.items.isNotEmpty()) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    citations.items.forEach { item ->
                        Surface(
                            shape = RoundedCornerShape(11.dp),
                            color = MaterialTheme.colorScheme.surfaceContainerHigh,
                            border = BorderStroke(0.6.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.3f)),
                            modifier = Modifier
                                .clip(RoundedCornerShape(11.dp))
                                .clickable { onInspectCitation(item) },
                        ) {
                            Row(
                                modifier = Modifier.padding(horizontal = 8.dp, vertical = 5.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                Box(
                                    modifier = Modifier
                                        .size(17.dp)
                                        .clip(CircleShape)
                                        .background(MaterialTheme.colorScheme.primaryContainer),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Text(
                                        text = "${item.number}",
                                        style = MaterialTheme.typography.labelSmall,
                                        fontFamily = FontFamily.Monospace,
                                        fontWeight = FontWeight.Bold,
                                        color = MaterialTheme.colorScheme.onPrimaryContainer,
                                    )
                                }
                                Text(
                                    text = item.source.fileName.ifBlank { "来源片段" },
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurface,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.widthIn(max = 150.dp),
                                )
                            }
                        }
                    }
                }
            }

            if (showFooterActions && !isStreamingThis && message.content.isNotBlank()) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    IconButton(
                        onClick = {
                            clipboard.setText(AnnotatedString(message.content))
                            copied = true
                        },
                        modifier = Modifier.size(30.dp),
                    ) {
                        Icon(
                            imageVector = if (copied) Icons.Rounded.Check else Icons.Rounded.ContentCopy,
                            contentDescription = if (copied) "已复制" else "复制回复",
                            modifier = Modifier.size(16.dp),
                            tint = if (copied) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    if (copied) {
                        Text(
                            text = "已复制",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.primary,
                        )
                    } else if (message.durationMs != null && message.durationMs > 0) {
                        Text(
                            text = "用时 ${formatElapsedMs(message.durationMs)}",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun StreamingDotsIndicator() {
    val transition = rememberInfiniteTransition(label = "streaming_dots")
    val dot1 by transition.animateFloat(
        initialValue = 0.25f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(tween(520), RepeatMode.Reverse),
        label = "dot1",
    )
    val dot2 by transition.animateFloat(
        initialValue = 0.25f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(tween(520, delayMillis = 160), RepeatMode.Reverse),
        label = "dot2",
    )
    val dot3 by transition.animateFloat(
        initialValue = 0.25f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(tween(520, delayMillis = 320), RepeatMode.Reverse),
        label = "dot3",
    )
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        modifier = Modifier.padding(vertical = 4.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            listOf(dot1, dot2, dot3).forEach { alpha ->
                Box(
                    modifier = Modifier
                        .size(7.dp)
                        .alpha(alpha)
                        .clip(CircleShape)
                        .background(MaterialTheme.colorScheme.primary),
                )
            }
        }
        Text(
            text = "正在生成回复…",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun HitlInterruptCard(
    interrupt: InterruptPayload,
    onResolve: (action: String, inputText: String?) -> Unit,
) {
    var inputDraft by remember(interrupt.interruptId) { mutableStateOf("") }

    FlTonalCard(
        modifier = Modifier.fillMaxWidth(),
        containerColor = MaterialTheme.colorScheme.tertiaryContainer.copy(alpha = 0.55f),
        borderColor = MaterialTheme.colorScheme.tertiary.copy(alpha = 0.28f),
    ) {
        Text(
            text = interrupt.title.ifBlank { "需要你的确认" },
            style = MaterialTheme.typography.titleSmall,
            fontWeight = FontWeight.SemiBold,
        )
        if (!interrupt.description.isNullOrBlank()) {
            Spacer(modifier = Modifier.height(4.dp))
            Text(
                text = interrupt.description,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        Spacer(modifier = Modifier.height(10.dp))
        if (interrupt.kind == "input") {
            OutlinedTextField(
                value = inputDraft,
                onValueChange = { inputDraft = it },
                label = { Text("补充信息") },
                shape = RoundedCornerShape(14.dp),
                modifier = Modifier.fillMaxWidth(),
            )
            Spacer(modifier = Modifier.height(8.dp))
            Button(
                onClick = { onResolve("input", inputDraft) },
                enabled = inputDraft.isNotBlank(),
                shape = RoundedCornerShape(14.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text("提交并继续")
            }
        } else {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                OutlinedButton(
                    onClick = { onResolve("reject", null) },
                    shape = RoundedCornerShape(14.dp),
                    modifier = Modifier.weight(1f),
                ) {
                    Text("拒绝")
                }
                Button(
                    onClick = { onResolve("approve", null) },
                    shape = RoundedCornerShape(14.dp),
                    modifier = Modifier.weight(1f),
                ) {
                    Text("同意继续")
                }
            }
        }
    }
}

@Composable
private fun ChatComposerBar(
    mediaRepository: DeviceMediaRepository,
    composerState: ChatComposerStateHolder,
    isStreaming: Boolean,
    mountedKbs: List<KnowledgeBaseItem>,
    customModelCount: Int,
    hasModelCatalog: Boolean,
    onRemoveKb: (String) -> Unit,
    onHideKeyboard: () -> Unit,
    onOpenKnowledgeBase: () -> Unit,
    onOpenModelPicker: () -> Unit,
    onSend: (text: String, attachments: List<ComposerAttachment>) -> Unit,
    onStop: () -> Unit,
    onStartVoiceCall: () -> Unit,
) {
    val text = composerState.inputText
    val pendingAttachments = composerState.pendingAttachments
    val attachmentPanelOpen = composerState.showAttachmentSheet
    val canSend = text.isNotBlank() || pendingAttachments.isNotEmpty()
    val submitCurrentInput: () -> Unit = {
        val trimmed = composerState.inputText.trim()
        val attachmentsSnapshot = composerState.pendingAttachments
        if ((trimmed.isNotEmpty() || attachmentsSnapshot.isNotEmpty()) && !isStreaming) {
            composerState.showAttachmentSheet = false
            composerState.inputText = ""
            composerState.pendingAttachments = emptyList()
            onSend(trimmed, attachmentsSnapshot)
        }
    }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(MaterialTheme.colorScheme.background)
            .navigationBarsPadding()
            .imePadding(),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 8.dp),
        ) {
            if (pendingAttachments.isNotEmpty()) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState())
                        .padding(bottom = 8.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    pendingAttachments.forEach { att ->
                        PendingAttachmentChip(
                            mediaRepository = mediaRepository,
                            attachment = att,
                            onRemove = { composerState.removeAttachment(att.id) },
                        )
                    }
                }
            }

            if (mountedKbs.isNotEmpty()) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState())
                        .padding(bottom = 6.dp),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    mountedKbs.forEach { kb ->
                        InputChip(
                            selected = true,
                            onClick = { onRemoveKb(kb.kbId) },
                            label = { Text(kb.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                            trailingIcon = {
                                Icon(
                                    imageVector = Icons.Rounded.Close,
                                    contentDescription = "取消挂载",
                                    modifier = Modifier.size(14.dp),
                                )
                            },
                        )
                    }
                }
            }

            // Doubao / ChatGPT 风格双层悬浮输入框：顶部宽敞输入区 + 底部快捷功能栏与主操作按钮
            Surface(
                shape = RoundedCornerShape(24.dp),
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                border = BorderStroke(0.8.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f)),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(modifier = Modifier.fillMaxWidth()) {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 42.dp)
                            .padding(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 6.dp),
                        contentAlignment = Alignment.CenterStart,
                    ) {
                        if (text.isEmpty()) {
                            Text(
                                text = "发消息或粘贴内容…",
                                style = MaterialTheme.typography.bodyLarge,
                                color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.68f),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        BasicTextField(
                            value = text,
                            onValueChange = { composerState.inputText = it },
                            minLines = 1,
                            maxLines = 5,
                            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                            keyboardActions = KeyboardActions(
                                onSend = {
                                    if (canSend && !isStreaming) submitCurrentInput()
                                },
                            ),
                            textStyle = MaterialTheme.typography.bodyLarge.copy(
                                color = MaterialTheme.colorScheme.onSurface,
                            ),
                            cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                            modifier = Modifier
                                .fillMaxWidth()
                                .onFocusChanged { focusState ->
                                    if (focusState.isFocused && composerState.showAttachmentSheet) {
                                        composerState.showAttachmentSheet = false
                                    }
                                },
                        )
                    }

                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(start = 8.dp, end = 8.dp, bottom = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        FilledTonalIconButton(
                            onClick = {
                                val nextOpen = !composerState.showAttachmentSheet
                                if (nextOpen) {
                                    onHideKeyboard()
                                }
                                composerState.showAttachmentSheet = nextOpen
                            },
                            modifier = Modifier.size(34.dp),
                            colors = IconButtonDefaults.filledTonalIconButtonColors(
                                containerColor = if (attachmentPanelOpen || pendingAttachments.isNotEmpty()) {
                                    MaterialTheme.colorScheme.primaryContainer
                                } else {
                                    MaterialTheme.colorScheme.surfaceContainerHighest
                                },
                                contentColor = if (attachmentPanelOpen || pendingAttachments.isNotEmpty()) {
                                    MaterialTheme.colorScheme.onPrimaryContainer
                                } else {
                                    MaterialTheme.colorScheme.onSurfaceVariant
                                },
                            ),
                        ) {
                            Icon(
                                imageVector = if (attachmentPanelOpen) Icons.Rounded.Close else Icons.Rounded.Add,
                                contentDescription = "更多功能与附件",
                                modifier = Modifier.size(19.dp),
                            )
                        }

                        if (hasModelCatalog) {
                            ComposerToolPill(
                                icon = Icons.Rounded.Tune,
                                label = "模型",
                                active = customModelCount > 0,
                                onClick = onOpenModelPicker,
                            )
                        }

                        Spacer(modifier = Modifier.weight(1f))

                        when {
                            isStreaming -> {
                                FilledIconButton(
                                    onClick = onStop,
                                    modifier = Modifier.size(36.dp),
                                    colors = IconButtonDefaults.filledIconButtonColors(
                                        containerColor = MaterialTheme.colorScheme.error,
                                        contentColor = MaterialTheme.colorScheme.onError,
                                    ),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.Stop,
                                        contentDescription = "停止生成",
                                        modifier = Modifier.size(18.dp),
                                    )
                                }
                            }
                            canSend -> {
                                FilledIconButton(
                                    onClick = submitCurrentInput,
                                    modifier = Modifier.size(36.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.ArrowUpward,
                                        contentDescription = "发送",
                                        modifier = Modifier.size(19.dp),
                                    )
                                }
                            }
                            else -> {
                                FilledIconButton(
                                    onClick = onStartVoiceCall,
                                    modifier = Modifier.size(36.dp),
                                    colors = IconButtonDefaults.filledIconButtonColors(
                                        containerColor = MaterialTheme.colorScheme.primaryContainer,
                                        contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
                                    ),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.GraphicEq,
                                        contentDescription = "实时语音通话",
                                        modifier = Modifier.size(19.dp),
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }

        AnimatedVisibility(visible = attachmentPanelOpen) {
            ComposerAttachmentTray(
                mediaRepository = mediaRepository,
                mountedKbCount = mountedKbs.size,
                pendingAttachments = pendingAttachments,
                onClose = { composerState.showAttachmentSheet = false },
                onOpenKnowledgeBase = onOpenKnowledgeBase,
                onStartVoiceCall = onStartVoiceCall,
                onToggleAttachment = { composerState.toggleAttachment(it) },
                onAddAttachments = { composerState.addAttachments(it) },
            )
        }
    }
}

@Composable
private fun ComposerToolPill(
    icon: ImageVector,
    label: String,
    active: Boolean,
    onClick: () -> Unit,
) {
    Surface(
        shape = FlPillShape,
        color = if (active) {
            MaterialTheme.colorScheme.primaryContainer
        } else {
            MaterialTheme.colorScheme.surfaceContainerHighest.copy(alpha = 0.72f)
        },
        modifier = Modifier
            .clip(FlPillShape)
            .clickable(onClick = onClick),
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = if (active) {
                    MaterialTheme.colorScheme.onPrimaryContainer
                } else {
                    MaterialTheme.colorScheme.onSurfaceVariant
                },
                modifier = Modifier.size(15.dp),
            )
            Text(
                text = label,
                style = MaterialTheme.typography.labelSmall,
                fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium,
                color = if (active) {
                    MaterialTheme.colorScheme.onPrimaryContainer
                } else {
                    MaterialTheme.colorScheme.onSurfaceVariant
                },
                maxLines = 1,
            )
        }
    }
}

@Composable
private fun PendingAttachmentChip(
    mediaRepository: DeviceMediaRepository,
    attachment: ComposerAttachment,
    onRemove: () -> Unit,
) {
    if (attachment.isImage) {
        val thumb by produceState<ImageBitmap?>(initialValue = null, key1 = attachment.uri) {
            value = mediaRepository.loadThumbnail(attachment.uri, sizePx = 160)
        }
        Box(modifier = Modifier.size(60.dp)) {
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f)),
                modifier = Modifier.fillMaxSize(),
            ) {
                if (thumb != null) {
                    Image(
                        bitmap = thumb!!,
                        contentDescription = attachment.displayName,
                        contentScale = ContentScale.Crop,
                        modifier = Modifier.fillMaxSize(),
                    )
                } else {
                    Box(contentAlignment = Alignment.Center) {
                        CircularProgressIndicator(modifier = Modifier.size(18.dp), strokeWidth = 2.dp)
                    }
                }
            }
            Surface(
                shape = CircleShape,
                color = Color.Black.copy(alpha = 0.62f),
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .padding(3.dp)
                    .size(18.dp)
                    .clip(CircleShape)
                    .clickable(onClick = onRemove),
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(
                        imageVector = Icons.Rounded.Close,
                        contentDescription = "移除图片",
                        tint = Color.White,
                        modifier = Modifier.size(12.dp),
                    )
                }
            }
        }
    } else {
        Surface(
            shape = RoundedCornerShape(14.dp),
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
            border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.45f)),
        ) {
            Row(
                modifier = Modifier.padding(start = 10.dp, end = 6.dp, top = 8.dp, bottom = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Description,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(18.dp),
                )
                Column(modifier = Modifier.widthIn(max = 140.dp)) {
                    Text(
                        text = attachment.displayName,
                        style = MaterialTheme.typography.labelMedium,
                        fontWeight = FontWeight.Medium,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    val sizeText = AttachmentMessageComposer.formatFileSize(attachment.sizeBytes)
                    if (sizeText.isNotBlank()) {
                        Text(
                            text = sizeText,
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                        )
                    }
                }
                IconButton(
                    onClick = onRemove,
                    modifier = Modifier.size(22.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Close,
                        contentDescription = "移除文件",
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.size(14.dp),
                    )
                }
            }
        }
    }
}
