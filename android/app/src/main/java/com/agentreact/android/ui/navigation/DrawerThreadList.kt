package com.agentreact.android.ui.navigation

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Checklist
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Forum
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.PushPin
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.ChatThreadItem
import com.agentreact.android.ui.theme.FlPillShape

@Composable
internal fun DrawerBatchControlBar(
    visibleCount: Int,
    batchMode: Boolean,
    allVisibleSelected: Boolean,
    selectedCount: Int,
    onToggleSelectAll: () -> Unit,
    onEnterBatchMode: () -> Unit,
    onExitBatchMode: () -> Unit,
) {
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
                    onClick = onToggleSelectAll,
                    contentPadding = PaddingValues(horizontal = 6.dp, vertical = 2.dp),
                    modifier = Modifier.height(30.dp),
                ) {
                    Text(
                        text = if (allVisibleSelected) "取消全选" else "全选",
                        style = MaterialTheme.typography.labelMedium,
                    )
                }
                Text(
                    text = "已选 $selectedCount",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            TextButton(
                onClick = onExitBatchMode,
                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 2.dp),
                modifier = Modifier.height(30.dp),
            ) {
                Text("完成", style = MaterialTheme.typography.labelMedium, fontWeight = FontWeight.SemiBold)
            }
        } else {
            Text(
                text = "历史会话 · $visibleCount",
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(start = 4.dp),
            )
            TextButton(
                onClick = onEnterBatchMode,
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
}

@Composable
internal fun DrawerThreadList(
    pinnedThreads: List<ChatThreadItem>,
    recentThreads: List<ChatThreadItem>,
    searchQuery: String,
    activePage: WorkspacePage,
    activeThreadId: String?,
    batchMode: Boolean,
    selectedThreadIds: Set<String>,
    onSelectThreadItem: (ChatThreadItem) -> Unit,
    onLongPressThreadItem: (ChatThreadItem) -> Unit,
    onTogglePin: (ChatThreadItem) -> Unit,
    onRequestRename: (ChatThreadItem) -> Unit,
    onRequestDelete: (ChatThreadItem) -> Unit,
    modifier: Modifier = Modifier,
) {
    LazyColumn(
        modifier = modifier,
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
                        onSelect = { onSelectThreadItem(thread) },
                        onLongPress = { onLongPressThreadItem(thread) },
                        onTogglePin = { onTogglePin(thread) },
                        onRename = { onRequestRename(thread) },
                        onDelete = { onRequestDelete(thread) },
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
                        onSelect = { onSelectThreadItem(thread) },
                        onLongPress = { onLongPressThreadItem(thread) },
                        onTogglePin = { onTogglePin(thread) },
                        onRename = { onRequestRename(thread) },
                        onDelete = { onRequestDelete(thread) },
                    )
                }
            }
        }
    }
}

@Composable
internal fun DrawerBatchActionBar(
    selectedCount: Int,
    allSelectedPinned: Boolean,
    onToggleBatchPin: () -> Unit,
    onRequestBatchDelete: () -> Unit,
) {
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
                enabled = selectedCount > 0,
                onClick = onToggleBatchPin,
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
                enabled = selectedCount > 0,
                onClick = onRequestBatchDelete,
            ) {
                Icon(
                    imageVector = Icons.Rounded.Delete,
                    contentDescription = null,
                    tint = if (selectedCount > 0) {
                        MaterialTheme.colorScheme.error
                    } else {
                        MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.45f)
                    },
                    modifier = Modifier.size(16.dp),
                )
                Spacer(modifier = Modifier.width(4.dp))
                Text(
                    text = "删除($selectedCount)",
                    style = MaterialTheme.typography.labelMedium,
                    color = if (selectedCount > 0) {
                        MaterialTheme.colorScheme.error
                    } else {
                        MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.45f)
                    },
                )
            }
        }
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
