package com.agentreact.android.ui.navigation

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.AutoAwesome
import androidx.compose.material.icons.rounded.ChatBubbleOutline
import androidx.compose.material.icons.rounded.Checklist
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Forum
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.PushPin
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.BuildConfig
import com.agentreact.android.core.network.ChatThreadItem
import com.agentreact.android.ui.theme.FlPillShape
import com.agentreact.android.ui.theme.FlStatusBadge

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
    threads: List<ChatThreadItem>,
    activeThreadId: String?,
    onSelectPage: (WorkspacePage) -> Unit,
    onNewChat: () -> Unit,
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
            .width(308.dp)
            .fillMaxHeight(),
        drawerContainerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        drawerShape = RoundedCornerShape(topEnd = 28.dp, bottomEnd = 28.dp),
    ) {
        Column(
            modifier = Modifier
                .fillMaxHeight()
                .statusBarsPadding()
                .navigationBarsPadding()
                .padding(horizontal = 14.dp, vertical = 12.dp),
        ) {
            // 品牌头部
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 6.dp, vertical = 4.dp),
            ) {
                Box(
                    modifier = Modifier
                        .size(36.dp)
                        .clip(RoundedCornerShape(12.dp))
                        .background(MaterialTheme.colorScheme.primary),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = Icons.Rounded.AutoAwesome,
                        contentDescription = null,
                        tint = MaterialTheme.colorScheme.onPrimary,
                        modifier = Modifier.size(19.dp),
                    )
                }
                Spacer(modifier = Modifier.width(10.dp))
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = "Universal Agent",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.Bold,
                        maxLines = 1,
                    )
                }
                FlStatusBadge(
                    text = "v${BuildConfig.VERSION_NAME}",
                    containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                    contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            Spacer(modifier = Modifier.height(12.dp))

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
                Text("开启新对话", fontWeight = FontWeight.SemiBold)
            }

            Spacer(modifier = Modifier.height(10.dp))

            // 对齐网页端左侧边栏：「对话」与「知识库」主工作区切换
            Surface(
                shape = FlPillShape,
                color = MaterialTheme.colorScheme.surfaceContainer,
                border = BorderStroke(0.6.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.25f)),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Row(
                    modifier = Modifier.padding(4.dp),
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    SegmentTab(
                        selected = activePage == WorkspacePage.CHAT,
                        label = "对话",
                        icon = Icons.Rounded.ChatBubbleOutline,
                        onClick = {
                            dismissKeyboard()
                            exitBatchMode()
                            onSelectPage(WorkspacePage.CHAT)
                        },
                        modifier = Modifier.weight(1f),
                    )
                    SegmentTab(
                        selected = activePage == WorkspacePage.KNOWLEDGE,
                        label = "知识库",
                        icon = Icons.AutoMirrored.Rounded.MenuBook,
                        onClick = {
                            dismissKeyboard()
                            exitBatchMode()
                            onSelectPage(WorkspacePage.KNOWLEDGE)
                        },
                        modifier = Modifier.weight(1f),
                    )
                }
            }

            Spacer(modifier = Modifier.height(10.dp))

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
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    if (batchMode) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            TextButton(
                                onClick = {
                                    selectedThreadIds = if (allVisibleSelected) {
                                        selectedThreadIds - visibleThreads.map { it.threadId }.toSet()
                                    } else {
                                        selectedThreadIds + visibleThreads.map { it.threadId }
                                    }
                                },
                                contentPadding = PaddingValues(horizontal = 6.dp, vertical = 2.dp),
                                modifier = Modifier.height(30.dp),
                            ) {
                                Text(
                                    text = if (allVisibleSelected) "取消全选" else "全选",
                                    style = MaterialTheme.typography.labelMedium,
                                )
                            }
                            Text(
                                text = "已选 ${selectedThreadIds.size}",
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        TextButton(
                            onClick = { exitBatchMode() },
                            contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                            modifier = Modifier.height(30.dp),
                        ) {
                            Text("完成", style = MaterialTheme.typography.labelMedium, fontWeight = FontWeight.SemiBold)
                        }
                    } else {
                        Text(
                            text = "历史会话 · ${visibleThreads.size}",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(start = 4.dp),
                        )
                        TextButton(
                            onClick = {
                                dismissKeyboard()
                                batchMode = true
                            },
                            contentPadding = PaddingValues(horizontal = 6.dp, vertical = 2.dp),
                            modifier = Modifier.height(30.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Checklist,
                                contentDescription = null,
                                modifier = Modifier.size(15.dp),
                            )
                            Spacer(modifier = Modifier.width(3.dp))
                            Text("批量操作", style = MaterialTheme.typography.labelSmall)
                        }
                    }
                }
            } else {
                Spacer(modifier = Modifier.height(10.dp))
            }

            LazyColumn(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                if (pinnedThreads.isEmpty() && recentThreads.isEmpty()) {
                    item {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(vertical = 32.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Forum,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.45f),
                                modifier = Modifier.size(28.dp),
                            )
                            Text(
                                text = if (searchQuery.isBlank()) "暂无历史会话" else "未找到匹配会话",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                } else {
                    if (pinnedThreads.isNotEmpty()) {
                        item(key = "section_pinned") {
                            DrawerSectionLabel("置顶对话")
                        }
                        items(pinnedThreads, key = { it.threadId }) { thread ->
                            DrawerThreadRow(
                                thread = thread,
                                selected = activePage == WorkspacePage.CHAT && thread.threadId == activeThreadId,
                                batchMode = batchMode,
                                batchChecked = thread.threadId in selectedThreadIds,
                                onSelect = {
                                    dismissKeyboard()
                                    if (batchMode) {
                                        toggleSelect(thread.threadId)
                                    } else {
                                        onSelectThread(thread.threadId)
                                    }
                                },
                                onLongPress = {
                                    dismissKeyboard()
                                    if (!batchMode) {
                                        batchMode = true
                                        selectedThreadIds = setOf(thread.threadId)
                                    } else {
                                        toggleSelect(thread.threadId)
                                    }
                                },
                                onTogglePin = { onPinThread(thread.threadId, !thread.isPinned) },
                                onRename = {
                                    renameDraft = thread.title
                                    renamingThread = thread
                                },
                                onDelete = { deletingThread = thread },
                            )
                        }
                    }
                    if (recentThreads.isNotEmpty()) {
                        item(key = "section_recent") {
                            DrawerSectionLabel(if (pinnedThreads.isNotEmpty()) "最近对话" else "历史会话")
                        }
                        items(recentThreads, key = { it.threadId }) { thread ->
                            DrawerThreadRow(
                                thread = thread,
                                selected = activePage == WorkspacePage.CHAT && thread.threadId == activeThreadId,
                                batchMode = batchMode,
                                batchChecked = thread.threadId in selectedThreadIds,
                                onSelect = {
                                    dismissKeyboard()
                                    if (batchMode) {
                                        toggleSelect(thread.threadId)
                                    } else {
                                        onSelectThread(thread.threadId)
                                    }
                                },
                                onLongPress = {
                                    dismissKeyboard()
                                    if (!batchMode) {
                                        batchMode = true
                                        selectedThreadIds = setOf(thread.threadId)
                                    } else {
                                        toggleSelect(thread.threadId)
                                    }
                                },
                                onTogglePin = { onPinThread(thread.threadId, !thread.isPinned) },
                                onRename = {
                                    renameDraft = thread.title
                                    renamingThread = thread
                                },
                                onDelete = { deletingThread = thread },
                            )
                        }
                    }
                }
            }

            // 批量操作底部动作条
            if (batchMode) {
                val selectedList = remember(threads, selectedThreadIds) {
                    threads.filter { it.threadId in selectedThreadIds }
                }
                val allSelectedPinned = selectedList.isNotEmpty() && selectedList.all { it.isPinned }
                Spacer(modifier = Modifier.height(6.dp))
                Surface(
                    shape = RoundedCornerShape(14.dp),
                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 8.dp, vertical = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceEvenly,
                    ) {
                        TextButton(
                            enabled = selectedList.isNotEmpty(),
                            onClick = {
                                val targetPin = !allSelectedPinned
                                selectedList.forEach { t ->
                                    if (t.isPinned != targetPin) {
                                        onPinThread(t.threadId, targetPin)
                                    }
                                }
                                exitBatchMode()
                            },
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.PushPin,
                                contentDescription = null,
                                modifier = Modifier.size(16.dp),
                            )
                            Spacer(modifier = Modifier.width(4.dp))
                            Text(
                                text = if (allSelectedPinned) "取消置顶" else "置顶",
                                style = MaterialTheme.typography.labelMedium,
                            )
                        }
                        TextButton(
                            enabled = selectedList.isNotEmpty(),
                            onClick = { confirmBatchDelete = true },
                        ) {
                            Icon(
                                imageVector = Icons.Rounded.Delete,
                                contentDescription = null,
                                tint = if (selectedList.isNotEmpty()) {
                                    MaterialTheme.colorScheme.error
                                } else {
                                    MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.45f)
                                },
                                modifier = Modifier.size(16.dp),
                            )
                            Spacer(modifier = Modifier.width(4.dp))
                            Text(
                                text = "删除(${selectedList.size})",
                                style = MaterialTheme.typography.labelMedium,
                                color = if (selectedList.isNotEmpty()) {
                                    MaterialTheme.colorScheme.error
                                } else {
                                    MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.45f)
                                },
                            )
                        }
                    }
                }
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

    renamingThread?.let { target ->
        AlertDialog(
            onDismissRequest = { renamingThread = null },
            title = { Text("重命名会话") },
            text = {
                OutlinedTextField(
                    value = renameDraft,
                    onValueChange = { renameDraft = it },
                    singleLine = true,
                    shape = RoundedCornerShape(14.dp),
                    label = { Text("会话标题") },
                )
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        val trimmed = renameDraft.trim()
                        if (trimmed.isNotEmpty()) onRenameThread(target.threadId, trimmed)
                        renamingThread = null
                    },
                ) { Text("保存") }
            },
            dismissButton = {
                TextButton(onClick = { renamingThread = null }) { Text("取消") }
            },
        )
    }

    deletingThread?.let { target ->
        AlertDialog(
            onDismissRequest = { deletingThread = null },
            title = { Text("删除会话") },
            text = { Text("确认删除「${target.title.ifBlank { "未命名对话" }}」？此操作不可撤销") },
            confirmButton = {
                TextButton(
                    onClick = {
                        onDeleteThread(target.threadId)
                        deletingThread = null
                    },
                ) { Text("删除", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = {
                TextButton(onClick = { deletingThread = null }) { Text("取消") }
            },
        )
    }

    if (confirmBatchDelete) {
        val count = selectedThreadIds.size
        AlertDialog(
            onDismissRequest = { confirmBatchDelete = false },
            title = { Text("批量删除会话") },
            text = { Text("确认删除已选中的 $count 个历史会话？此操作不可撤销") },
            confirmButton = {
                TextButton(
                    onClick = {
                        val toDelete = selectedThreadIds.toList()
                        confirmBatchDelete = false
                        exitBatchMode()
                        toDelete.forEach { id -> onDeleteThread(id) }
                    },
                ) { Text("删除", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = {
                TextButton(onClick = { confirmBatchDelete = false }) { Text("取消") }
            },
        )
    }
}

@Composable
private fun DrawerSectionLabel(text: String) {
    Text(
        text = text,
        style = MaterialTheme.typography.labelSmall,
        fontWeight = FontWeight.SemiBold,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(start = 8.dp, top = 8.dp, bottom = 4.dp),
    )
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun DrawerThreadRow(
    thread: ChatThreadItem,
    selected: Boolean,
    batchMode: Boolean,
    batchChecked: Boolean,
    onSelect: () -> Unit,
    onLongPress: () -> Unit,
    onTogglePin: () -> Unit,
    onRename: () -> Unit,
    onDelete: () -> Unit,
) {
    var menuOpen by remember(thread.threadId) { mutableStateOf(false) }
    val bgColor by animateColorAsState(
        targetValue = when {
            batchMode && batchChecked -> MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.55f)
            selected -> MaterialTheme.colorScheme.secondaryContainer
            else -> Color.Transparent
        },
        animationSpec = tween(durationMillis = 160),
        label = "thread_bg",
    )

    Surface(
        shape = RoundedCornerShape(14.dp),
        color = bgColor,
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .combinedClickable(
                onClick = onSelect,
                onLongClick = onLongPress,
            ),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = if (batchMode) 4.dp else 10.dp, end = 4.dp, top = 7.dp, bottom = 7.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (batchMode) {
                Checkbox(
                    checked = batchChecked,
                    onCheckedChange = { onSelect() },
                    modifier = Modifier.size(30.dp),
                )
                Spacer(modifier = Modifier.width(6.dp))
            } else if (selected) {
                Box(
                    modifier = Modifier
                        .width(3.dp)
                        .height(16.dp)
                        .clip(FlPillShape)
                        .background(MaterialTheme.colorScheme.primary),
                )
                Spacer(modifier = Modifier.width(8.dp))
            }
            if (thread.isPinned) {
                Icon(
                    imageVector = Icons.Rounded.PushPin,
                    contentDescription = "已置顶",
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(13.dp),
                )
                Spacer(modifier = Modifier.width(6.dp))
            }
            Text(
                text = thread.title.ifBlank { "未命名对话" },
                style = MaterialTheme.typography.bodyMedium,
                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                color = if (selected) MaterialTheme.colorScheme.onSecondaryContainer else MaterialTheme.colorScheme.onSurface,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            if (!batchMode) {
                Box {
                    IconButton(
                        onClick = { menuOpen = true },
                        modifier = Modifier.size(30.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Rounded.MoreVert,
                            contentDescription = "会话操作",
                            modifier = Modifier.size(16.dp),
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    DropdownMenu(
                        expanded = menuOpen,
                        onDismissRequest = { menuOpen = false },
                        shape = RoundedCornerShape(16.dp),
                        modifier = Modifier.width(156.dp),
                    ) {
                        DropdownMenuItem(
                            text = { Text(if (thread.isPinned) "取消置顶" else "置顶") },
                            leadingIcon = { Icon(Icons.Rounded.PushPin, contentDescription = null) },
                            onClick = {
                                menuOpen = false
                                onTogglePin()
                            },
                        )
                        DropdownMenuItem(
                            text = { Text("重命名") },
                            leadingIcon = { Icon(Icons.Rounded.Edit, contentDescription = null) },
                            onClick = {
                                menuOpen = false
                                onRename()
                            },
                        )
                        DropdownMenuItem(
                            text = { Text("删除", color = MaterialTheme.colorScheme.error) },
                            leadingIcon = {
                                Icon(
                                    Icons.Rounded.Delete,
                                    contentDescription = null,
                                    tint = MaterialTheme.colorScheme.error,
                                )
                            },
                            onClick = {
                                menuOpen = false
                                onDelete()
                            },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun SegmentTab(
    selected: Boolean,
    label: String,
    icon: ImageVector,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val bgColor by animateColorAsState(
        targetValue = if (selected) MaterialTheme.colorScheme.surfaceContainerLowest else Color.Transparent,
        animationSpec = tween(durationMillis = 160),
        label = "drawer_seg_bg",
    )
    val fgColor by animateColorAsState(
        targetValue = if (selected) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
        animationSpec = tween(durationMillis = 160),
        label = "drawer_seg_fg",
    )
    Surface(
        shape = FlPillShape,
        color = bgColor,
        border = if (selected) BorderStroke(0.6.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.28f)) else null,
        modifier = modifier
            .clip(FlPillShape)
            .clickable(onClick = onClick),
    ) {
        Row(
            modifier = Modifier.padding(vertical = 8.dp),
            horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = fgColor,
                modifier = Modifier.size(16.dp),
            )
            Spacer(modifier = Modifier.width(5.dp))
            Text(
                text = label,
                style = MaterialTheme.typography.labelMedium,
                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                color = fgColor,
                maxLines = 1,
            )
        }
    }
}
