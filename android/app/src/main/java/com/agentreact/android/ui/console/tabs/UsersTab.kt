package com.agentreact.android.ui.console.tabs

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Logout
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material3.CircularProgressIndicator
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
import com.agentreact.android.core.network.ConsoleUserItem
import com.agentreact.android.ui.console.ConsoleStatusPill
import com.agentreact.android.ui.theme.FlDataTable
import com.agentreact.android.ui.theme.FlTableColumn
import com.agentreact.android.ui.theme.FlTableFilter

@Composable
fun UsersTab(
    users: List<ConsoleUserItem>,
    canWrite: Boolean,
    currentUserId: Int?,
    loading: Boolean,
    busy: Boolean,
    onToggleStatus: (Int, Boolean) -> Unit,
    onEditUser: (ConsoleUserItem) -> Unit,
    onRevokeSessions: (ConsoleUserItem) -> Unit,
    onDeleteUser: (ConsoleUserItem) -> Unit,
) {
    if (loading && users.isEmpty()) {
        Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            CircularProgressIndicator()
        }
        return
    }

    val statusFilters = remember {
        listOf(
            FlTableFilter<ConsoleUserItem>(
                id = "status",
                label = "状态",
                options = listOf("active" to "正常", "disabled" to "已禁用"),
                valueOf = { it.status },
            ),
        )
    }
    val userColumns = remember(canWrite, busy, currentUserId) {
        buildList<FlTableColumn<ConsoleUserItem>> {
            add(
                FlTableColumn("user", "用户", 168.dp, sortKey = { it.username.lowercase() }) { u ->
                    Column {
                        Text(
                            text = if (u.id == currentUserId) "${u.username}（当前）" else u.username,
                            style = MaterialTheme.typography.bodyMedium,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        if (u.email.isNotBlank()) {
                            Text(
                                text = u.email,
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                },
            )
            add(
                FlTableColumn("roles", "角色", 120.dp) { u ->
                    Text(
                        text = u.roles.joinToString(", ").ifBlank { "-" },
                        style = MaterialTheme.typography.bodySmall,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
            )
            add(
                FlTableColumn("sessions", "会话数", 76.dp, sortKey = { it.activeSessions }) { u ->
                    Text("${u.activeSessions}", style = MaterialTheme.typography.bodySmall)
                },
            )
            add(
                FlTableColumn("status", "状态", 92.dp, sortKey = { it.status }) { u ->
                    val active = u.status == "active"
                    if (canWrite && u.id != currentUserId) {
                        Switch(
                            checked = active,
                            enabled = !busy,
                            onCheckedChange = { checked -> onToggleStatus(u.id, checked) },
                        )
                    } else {
                        ConsoleStatusPill(label = if (active) "正常" else "已禁用", active = active)
                    }
                },
            )
            if (canWrite) {
                add(
                    FlTableColumn("actions", "操作", 132.dp) { u ->
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            IconButton(
                                enabled = !busy,
                                modifier = Modifier.size(36.dp),
                                onClick = { onEditUser(u) },
                            ) {
                                Icon(
                                    Icons.Rounded.Edit,
                                    contentDescription = "编辑用户",
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                            IconButton(
                                enabled = !busy && u.activeSessions > 0,
                                modifier = Modifier.size(36.dp),
                                onClick = { onRevokeSessions(u) },
                            ) {
                                Icon(
                                    Icons.AutoMirrored.Rounded.Logout,
                                    contentDescription = "强制下线",
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                            IconButton(
                                enabled = !busy && u.id != currentUserId,
                                modifier = Modifier.size(36.dp),
                                onClick = { onDeleteUser(u) },
                            ) {
                                Icon(
                                    Icons.Rounded.Delete,
                                    contentDescription = "删除用户",
                                    tint = if (u.id != currentUserId) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.outline,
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
        label = "用户",
        data = users,
        columns = userColumns,
        filters = statusFilters,
        getRowId = { it.id.toString() },
        searchText = { "${it.username} ${it.email} ${it.roles.joinToString(" ")}" },
        modifier = Modifier.fillMaxSize(),
    )
}
