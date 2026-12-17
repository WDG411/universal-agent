package com.agentreact.android.ui.navigation

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.PhoneForwarded
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material3.Button
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.ChatThreadItem
import com.agentreact.android.ui.theme.BrandRhinoIcon
import com.agentreact.android.ui.theme.FlPillShape
import com.agentreact.android.ui.theme.LocalSemanticColors
import com.agentreact.android.ui.theme.SegmentedPillTabs

enum class WorkspacePage {
    CHAT,
    KNOWLEDGE,
    SETTINGS,
    CONSOLE,
}

@Composable
fun DrawerContent(
    username: String,
    activePage: WorkspacePage,
    knowledgeEnabled: Boolean = true,
    hasPstnDraft: Boolean = false,
    threads: List<ChatThreadItem>,
    activeThreadId: String?,
    onCloseDrawer: () -> Unit = {},
    onSelectPage: (WorkspacePage) -> Unit,
    onNewChat: () -> Unit,
    onOpenPstnCall: () -> Unit = {},
    onSelectThread: (String) -> Unit,
    onRenameThread: (threadId: String, title: String) -> Unit,
    onPinThread: (threadId: String, pinned: Boolean) -> Unit,
    onDeleteThread: (threadId: String) -> Unit,
) {
    val focusManager = LocalFocusManager.current
    val keyboardController = LocalSoftwareKeyboardController.current
    fun dismissKeyboard() {
        focusManager.clearFocus(force = true)
        keyboardController?.hide()
    }

    var searchQuery by remember { mutableStateOf("") }
    var renamingThread by remember { mutableStateOf<ChatThreadItem?>(null) }
    var renameDraft by remember { mutableStateOf("") }
    var deletingThread by remember { mutableStateOf<ChatThreadItem?>(null) }

    // 历史会话批量操作状态
    var batchMode by remember { mutableStateOf(false) }
    var selectedThreadIds by remember { mutableStateOf<Set<String>>(emptySet()) }
    var confirmBatchDelete by remember { mutableStateOf(false) }

    val (pinnedThreads, recentThreads) = remember(threads, searchQuery) {
        val q = searchQuery.trim().lowercase()
        val list = if (q.isEmpty()) threads else threads.filter { it.title.lowercase().contains(q) }
        list.partition { it.isPinned }
    }
    val visibleThreads = remember(pinnedThreads, recentThreads) { pinnedThreads + recentThreads }

    LaunchedEffect(threads) {
        val validIds = threads.mapTo(HashSet()) { it.threadId }
        val pruned = selectedThreadIds.filterTo(HashSet()) { it in validIds }
        if (pruned.size != selectedThreadIds.size) {
            selectedThreadIds = pruned
        }
        if (threads.isEmpty() && batchMode) {
            batchMode = false
        }
    }

    fun exitBatchMode() {
        batchMode = false
        selectedThreadIds = emptySet()
    }

    fun toggleSelect(threadId: String) {
        selectedThreadIds = if (threadId in selectedThreadIds) {
            selectedThreadIds - threadId
        } else {
            selectedThreadIds + threadId
        }
    }

    ModalDrawerSheet(
        modifier = Modifier
            .width(320.dp)
            .fillMaxHeight(),
        drawerContainerColor = LocalSemanticColors.current.cardSurface,
        drawerShape = RoundedCornerShape(topEnd = 28.dp, bottomEnd = 28.dp),
    ) {
        Column(
            modifier = Modifier
                .fillMaxHeight()
                .statusBarsPadding()
                .navigationBarsPadding()
                .padding(horizontal = 16.dp, vertical = 14.dp),
        ) {
            // 品牌头部（32dp 品牌图标 + headlineMedium 标题 + 36dp 关闭钮）
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(vertical = 4.dp),
            ) {
                BrandRhinoIcon(
                    size = 32.dp,
                    cornerRadius = 10.dp,
                )
                Spacer(modifier = Modifier.width(10.dp))
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = "Universal Agent",
                        style = MaterialTheme.typography.headlineMedium,
                        color = MaterialTheme.colorScheme.onSurface,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Surface(
                    shape = CircleShape,
                    color = MaterialTheme.colorScheme.surfaceContainerLow,
                    border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
                    modifier = Modifier
                        .size(36.dp)
                        .clip(CircleShape)
                        .clickable {
                            dismissKeyboard()
                            onCloseDrawer()
                        },
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        Icon(
                            imageVector = Icons.Rounded.Close,
                            contentDescription = "关闭抽屉",
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                }
            }

            Spacer(modifier = Modifier.height(14.dp))

            Button(
                onClick = {
                    dismissKeyboard()
                    exitBatchMode()
                    onNewChat()
                },
                shape = FlPillShape,
                modifier = Modifier
                    .fillMaxWidth()
                    .height(44.dp),
            ) {
                Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(modifier = Modifier.width(6.dp))
                Text("新对话", style = MaterialTheme.typography.labelLarge)
            }

            Spacer(modifier = Modifier.height(8.dp))

            Button(
                onClick = {
                    dismissKeyboard()
                    exitBatchMode()
                    onOpenPstnCall()
                },
                shape = FlPillShape,
                modifier = Modifier
                    .fillMaxWidth()
                    .height(44.dp),
            ) {
                Icon(Icons.Rounded.PhoneForwarded, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(modifier = Modifier.width(6.dp))
                Text(
                    text = if (hasPstnDraft) "代打电话 · 草稿" else "代打电话",
                    style = MaterialTheme.typography.labelLarge,
                )
            }

            Spacer(modifier = Modifier.height(12.dp))

            // 对话 / 知识库 双段胶囊滑动 Tab（管理员关闭知识库入口时隐藏）
            if (knowledgeEnabled) {
                SegmentedPillTabs(
                    items = listOf(WorkspacePage.CHAT, WorkspacePage.KNOWLEDGE),
                    selectedItem = if (activePage == WorkspacePage.KNOWLEDGE) WorkspacePage.KNOWLEDGE else WorkspacePage.CHAT,
                    labelProvider = { if (it == WorkspacePage.KNOWLEDGE) "知识库" else "对话" },
                    onSelect = { page ->
                        dismissKeyboard()
                        exitBatchMode()
                        onSelectPage(page)
                    },
                    height = 38.dp,
                )

                Spacer(modifier = Modifier.height(10.dp))
            }

            // 搜索历史会话胶囊条
            Surface(
                shape = FlPillShape,
                color = MaterialTheme.colorScheme.surfaceContainer,
                border = BorderStroke(0.6.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.25f)),
                modifier = Modifier
                    .fillMaxWidth()
                    .height(40.dp),
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Search,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.size(17.dp),
                    )
                    Spacer(modifier = Modifier.width(8.dp))
                    Box(
                        modifier = Modifier.weight(1f),
                        contentAlignment = Alignment.CenterStart,
                    ) {
                        if (searchQuery.isEmpty()) {
                            Text(
                                text = "搜索历史会话",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.72f),
                                maxLines = 1,
                            )
                        }
                        BasicTextField(
                            value = searchQuery,
                            onValueChange = { searchQuery = it },
                            singleLine = true,
                            textStyle = MaterialTheme.typography.bodySmall.copy(
                                color = MaterialTheme.colorScheme.onSurface,
                            ),
                            cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                    if (searchQuery.isNotEmpty()) {
                        IconButton(
                            onClick = { searchQuery = "" },
                            modifier = Modifier.size(24.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Close,
                                contentDescription = "清空搜索",
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.size(15.dp),
                            )
                        }
                    }
                }
            }

            // 历史会话批量操作控制条
            if (visibleThreads.isNotEmpty()) {
                Spacer(modifier = Modifier.height(6.dp))
                val allVisibleSelected = visibleThreads.all { it.threadId in selectedThreadIds }
                DrawerBatchControlBar(
                    batchMode = batchMode,
                    allVisibleSelected = allVisibleSelected,
                    selectedCount = selectedThreadIds.size,
                    onToggleSelectAll = {
                        selectedThreadIds = if (allVisibleSelected) {
                            selectedThreadIds - visibleThreads.map { it.threadId }.toSet()
                        } else {
                            selectedThreadIds + visibleThreads.map { it.threadId }
                        }
                    },
                    onEnterBatchMode = {
                        dismissKeyboard()
                        batchMode = true
                    },
                    onExitBatchMode = { exitBatchMode() },
                )
            } else {
                Spacer(modifier = Modifier.height(10.dp))
            }

            DrawerThreadList(
                pinnedThreads = pinnedThreads,
                recentThreads = recentThreads,
                searchQuery = searchQuery,
                activePage = activePage,
                activeThreadId = activeThreadId,
                batchMode = batchMode,
                selectedThreadIds = selectedThreadIds,
                onSelectThreadItem = { thread ->
                    dismissKeyboard()
                    if (batchMode) {
                        toggleSelect(thread.threadId)
                    } else {
                        onSelectThread(thread.threadId)
                    }
                },
                onLongPressThreadItem = { thread ->
                    dismissKeyboard()
                    if (!batchMode) {
                        batchMode = true
                        selectedThreadIds = setOf(thread.threadId)
                    } else {
                        toggleSelect(thread.threadId)
                    }
                },
                onTogglePin = { thread -> onPinThread(thread.threadId, !thread.isPinned) },
                onRequestRename = { thread ->
                    renameDraft = thread.title
                    renamingThread = thread
                },
                onRequestDelete = { thread -> deletingThread = thread },
                modifier = Modifier.weight(1f),
            )

            // 批量操作底部动作条
            if (batchMode) {
                val selectedList = remember(threads, selectedThreadIds) {
                    threads.filter { it.threadId in selectedThreadIds }
                }
                val allSelectedPinned = selectedList.isNotEmpty() && selectedList.all { it.isPinned }
                Spacer(modifier = Modifier.height(6.dp))
                DrawerBatchActionBar(
                    selectedCount = selectedList.size,
                    allSelectedPinned = allSelectedPinned,
                    onToggleBatchPin = {
                        val targetPin = !allSelectedPinned
                        selectedList.forEach { t ->
                            if (t.isPinned != targetPin) {
                                onPinThread(t.threadId, targetPin)
                            }
                        }
                        exitBatchMode()
                    },
                    onRequestBatchDelete = { confirmBatchDelete = true },
                )
            }

            Spacer(modifier = Modifier.height(6.dp))
            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.25f))
            Spacer(modifier = Modifier.height(6.dp))

            // 底部极简账号栏：点击直接进入设置页
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = if (activePage == WorkspacePage.SETTINGS) {
                    MaterialTheme.colorScheme.secondaryContainer
                } else {
                    Color.Transparent
                },
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(14.dp))
                    .clickable {
                        dismissKeyboard()
                        exitBatchMode()
                        onSelectPage(WorkspacePage.SETTINGS)
                    },
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 8.dp, vertical = 9.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(
                        modifier = Modifier
                            .size(34.dp)
                            .clip(CircleShape)
                            .background(MaterialTheme.colorScheme.primaryContainer),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = username.take(1).uppercase().ifBlank { "U" },
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.Bold,
                            color = MaterialTheme.colorScheme.onPrimaryContainer,
                        )
                    }
                    Spacer(modifier = Modifier.width(10.dp))
                    Text(
                        text = username.ifBlank { "已登录账号" },
                        style = MaterialTheme.typography.bodyMedium,
                        fontWeight = FontWeight.SemiBold,
                        color = if (activePage == WorkspacePage.SETTINGS) {
                            MaterialTheme.colorScheme.onSecondaryContainer
                        } else {
                            MaterialTheme.colorScheme.onSurface
                        },
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    Icon(
                        imageVector = Icons.Rounded.Settings,
                        contentDescription = "打开设置",
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.size(20.dp),
                    )
                }
            }
        }
    }

    DrawerThreadDialogs(
        renamingThread = renamingThread,
        renameDraft = renameDraft,
        onRenameDraftChange = { renameDraft = it },
        onConfirmRename = onRenameThread,
        onDismissRename = { renamingThread = null },
        deletingThread = deletingThread,
        onConfirmDelete = onDeleteThread,
        onDismissDelete = { deletingThread = null },
        confirmBatchDelete = confirmBatchDelete,
        selectedCount = selectedThreadIds.size,
        onConfirmBatchDelete = {
            val toDelete = selectedThreadIds.toList()
            confirmBatchDelete = false
            exitBatchMode()
            toDelete.forEach { id -> onDeleteThread(id) }
        },
        onDismissBatchDelete = { confirmBatchDelete = false },
    )
}
