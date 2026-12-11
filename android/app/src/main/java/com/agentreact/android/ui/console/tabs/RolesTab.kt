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
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentreact.android.core.network.ConsoleRoleItem
import com.agentreact.android.ui.console.ConsoleStatusPill
import com.agentreact.android.ui.theme.FlDataTable
import com.agentreact.android.ui.theme.FlTableColumn
import com.agentreact.android.ui.theme.FlTableFilter

@Composable
fun RolesTab(
    roles: List<ConsoleRoleItem>,
    canWrite: Boolean,
    loading: Boolean,
    busy: Boolean,
    onCreateRole: () -> Unit,
    onEditRole: (ConsoleRoleItem) -> Unit,
    onDeleteRole: (ConsoleRoleItem) -> Unit,
) {
    if (loading && roles.isEmpty()) {
        Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            CircularProgressIndicator()
        }
        return
    }

    val roleFilters = remember {
        listOf(
            FlTableFilter<ConsoleRoleItem>(
                id = "type",
                label = "类型",
                options = listOf("system" to "系统内置", "custom" to "自定义"),
                valueOf = { if (it.isSystem) "system" else "custom" },
            ),
        )
    }
    val roleColumns = remember(canWrite, busy) {
        buildList<FlTableColumn<ConsoleRoleItem>> {
            add(
                FlTableColumn("name", "角色", 156.dp, sortKey = { it.name.lowercase() }) { r ->
                    Column {
                        Text(
                            text = r.name,
                            style = MaterialTheme.typography.bodyMedium,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = r.code,
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                },
            )
            add(
                FlTableColumn("type", "类型", 88.dp) { r ->
                    ConsoleStatusPill(label = if (r.isSystem) "系统内置" else "自定义", active = r.isSystem)
                },
            )
            add(
                FlTableColumn("perms", "权限数", 78.dp, sortKey = { it.permissions.size }) { r ->
                    Text("${r.permissions.size}", style = MaterialTheme.typography.bodySmall)
                },
            )
            add(
                FlTableColumn("users", "用户数", 78.dp, sortKey = { it.userCount }) { r ->
                    Text("${r.userCount}", style = MaterialTheme.typography.bodySmall)
                },
            )
            add(
                FlTableColumn("desc", "描述", 160.dp) { r ->
                    Text(
                        text = r.description.ifBlank { "-" },
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
            )
            if (canWrite) {
                add(
                    FlTableColumn("actions", "操作", 104.dp) { r ->
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            IconButton(
                                enabled = !busy,
                                modifier = Modifier.size(36.dp),
                                onClick = { onEditRole(r) },
                            ) {
                                Icon(
                                    Icons.Rounded.Edit,
                                    contentDescription = "编辑角色与权限",
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                            IconButton(
                                enabled = !busy && !r.isSystem,
                                modifier = Modifier.size(36.dp),
                                onClick = { onDeleteRole(r) },
                            ) {
                                Icon(
                                    Icons.Rounded.Delete,
                                    contentDescription = "删除角色",
                                    tint = if (!r.isSystem) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.outline,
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
        label = "角色",
        data = roles,
        columns = roleColumns,
        filters = roleFilters,
        getRowId = { it.code },
        searchText = { "${it.name} ${it.code} ${it.description}" },
        action = if (canWrite) {
            {
                FilledTonalButton(enabled = !busy, onClick = onCreateRole) {
                    Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.width(4.dp))
                    Text("新建角色")
                }
            }
        } else null,
        modifier = Modifier.fillMaxSize(),
    )
}
