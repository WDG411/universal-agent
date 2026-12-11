package com.agentreact.android.ui.console.tabs

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Send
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
import com.agentreact.android.core.network.MailAccountItem
import com.agentreact.android.ui.console.ConsoleStatusPill
import com.agentreact.android.ui.theme.FlDataTable
import com.agentreact.android.ui.theme.FlTableColumn
import com.agentreact.android.ui.theme.FlTableFilter

@Composable
fun MailTab(
    mailAccounts: List<MailAccountItem>,
    canWrite: Boolean,
    loading: Boolean,
    busy: Boolean,
    onToggleMail: (String, Boolean) -> Unit,
    onCreateMail: () -> Unit,
    onEditMail: (MailAccountItem) -> Unit,
    onTestMail: (MailAccountItem) -> Unit,
    onDeleteMail: (MailAccountItem) -> Unit,
) {
    if (loading && mailAccounts.isEmpty()) {
        Box(modifier = Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            CircularProgressIndicator()
        }
        return
    }

    val mailFilters = remember {
        listOf(
            FlTableFilter<MailAccountItem>(
                id = "status",
                label = "状态",
                options = listOf("enabled" to "已启用", "disabled" to "已停用"),
                valueOf = { if (it.enabled) "enabled" else "disabled" },
            ),
        )
    }
    val mailColumns = remember(canWrite, busy) {
        buildList<FlTableColumn<MailAccountItem>> {
            add(
                FlTableColumn("name", "发信账号", 170.dp, sortKey = { it.name.lowercase() }) { m ->
                    Column {
                        Text(
                            text = m.name,
                            style = MaterialTheme.typography.bodyMedium,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = m.fromEmail.ifBlank { m.username },
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                },
            )
            add(
                FlTableColumn("smtp", "SMTP", 160.dp) { m ->
                    Text(
                        text = "${m.smtpHost}:${m.smtpPort}",
                        style = MaterialTheme.typography.bodySmall,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
            )
            add(
                FlTableColumn("priority", "优先级", 72.dp, sortKey = { it.priority }) { m ->
                    Text("${m.priority}", style = MaterialTheme.typography.bodySmall)
                },
            )
            add(
                FlTableColumn("enabled", "启用", 84.dp, sortKey = { it.enabled }) { m ->
                    if (canWrite) {
                        Switch(
                            checked = m.enabled,
                            enabled = !busy,
                            onCheckedChange = { checked -> onToggleMail(m.id, checked) },
                        )
                    } else {
                        ConsoleStatusPill(label = if (m.enabled) "已启用" else "已停用", active = m.enabled)
                    }
                },
            )
            if (canWrite) {
                add(
                    FlTableColumn("actions", "操作", 132.dp) { m ->
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            IconButton(
                                enabled = !busy,
                                modifier = Modifier.size(36.dp),
                                onClick = { onEditMail(m) },
                            ) {
                                Icon(
                                    Icons.Rounded.Edit,
                                    contentDescription = "编辑邮箱配置",
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                            IconButton(
                                enabled = !busy,
                                modifier = Modifier.size(36.dp),
                                onClick = { onTestMail(m) },
                            ) {
                                Icon(
                                    Icons.AutoMirrored.Rounded.Send,
                                    contentDescription = "发送测试邮件",
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                            IconButton(
                                enabled = !busy,
                                modifier = Modifier.size(36.dp),
                                onClick = { onDeleteMail(m) },
                            ) {
                                Icon(
                                    Icons.Rounded.Delete,
                                    contentDescription = "删除邮箱",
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
        label = "邮箱账号",
        data = mailAccounts,
        columns = mailColumns,
        filters = mailFilters,
        getRowId = { it.id },
        searchText = { "${it.name} ${it.fromEmail} ${it.smtpHost}" },
        action = if (canWrite) {
            {
                FilledTonalButton(enabled = !busy, onClick = onCreateMail) {
                    Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.width(4.dp))
                    Text("新增邮箱")
                }
            }
        } else null,
        modifier = Modifier.fillMaxSize(),
    )
}
