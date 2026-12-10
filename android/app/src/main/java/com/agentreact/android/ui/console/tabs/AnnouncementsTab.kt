package com.agentreact.android.ui.console.tabs

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.AnnouncementItem
import com.agentreact.android.ui.console.ConsoleStatusPill
import com.agentreact.android.ui.theme.FlDataTable
import com.agentreact.android.ui.theme.FlTableColumn
import com.agentreact.android.ui.theme.FlTableFilter

@Composable
fun AnnouncementsTab(
    announcements: List<AnnouncementItem>,
    canWrite: Boolean,
    loading: Boolean,
    busy: Boolean,
    onToggleAnnouncement: (String, Boolean) -> Unit,
    onCreateAnnouncement: () -> Unit,
    onEditAnnouncement: (AnnouncementItem) -> Unit,
    onDeleteAnnouncement: (AnnouncementItem) -> Unit,
) {
    if (loading && announcements.isEmpty()) {
        Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            CircularProgressIndicator()
        }
        return
    }

    val annFilters = remember {
        listOf(
            FlTableFilter<AnnouncementItem>(
                id = "published",
                label = "状态",
                options = listOf("published" to "已发布", "draft" to "未发布"),
                valueOf = { if (it.published) "published" else "draft" },
            ),
            FlTableFilter<AnnouncementItem>(
                id = "level",
                label = "级别",
                options = listOf("info" to "通知", "warning" to "提醒", "critical" to "紧急"),
                valueOf = { it.level },
            ),
        )
    }
    val annColumns = remember(canWrite, busy) {
        buildList<FlTableColumn<AnnouncementItem>> {
            add(
                FlTableColumn("title", "标题与内容", 200.dp, sortKey = { it.title.lowercase() }) { a ->
                    Column {
                        Text(
                            text = a.title,
                            style = MaterialTheme.typography.bodyMedium,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = a.content,
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                },
            )
            add(
                FlTableColumn("level", "级别", 78.dp, sortKey = { it.level }) { a ->
                    val label = when (a.level) {
                        "warning" -> "提醒"
                        "critical" -> "紧急"
                        else -> "通知"
                    }
                    ConsoleStatusPill(label = label, active = a.level != "info")
                },
            )
            add(
                FlTableColumn("published", "发布", 84.dp, sortKey = { it.published }) { a ->
                    if (canWrite) {
                        Switch(
                            checked = a.published,
                            enabled = !busy,
                            onCheckedChange = { checked -> onToggleAnnouncement(a.id, checked) },
                        )
                    } else {
                        ConsoleStatusPill(label = if (a.published) "已发布" else "未发布", active = a.published)
                    }
                },
            )
            if (canWrite) {
                add(
                    FlTableColumn("actions", "操作", 104.dp) { a ->
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            IconButton(enabled = !busy, onClick = { onEditAnnouncement(a) }) {
                                Icon(Icons.Rounded.Edit, contentDescription = "编辑公告", modifier = Modifier.size(18.dp))
                            }
                            IconButton(enabled = !busy, onClick = { onDeleteAnnouncement(a) }) {
                                Icon(
                                    Icons.Rounded.Delete,
                                    contentDescription = "删除公告",
                                    tint = MaterialTheme.colorScheme.error,
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                        }
                    },
                )
            }
        }
    }

    FlDataTable(
        label = "公告",
        data = announcements,
        columns = annColumns,
        filters = annFilters,
        getRowId = { it.id },
        searchText = { "${it.title} ${it.content}" },
        action = if (canWrite) {
            {
                FilledTonalButton(enabled = !busy, onClick = onCreateAnnouncement) {
                    Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.width(4.dp))
                    Text("新建公告")
                }
            }
        } else null,
        modifier = Modifier.fillMaxSize(),
    )
}
